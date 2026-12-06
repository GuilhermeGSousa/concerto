use std::{path::Path, sync::Arc, thread::JoinHandle};

use anyhow::Context;
use concerto_animation_editor::{ClipFacts, preview::ShowClipScene, read_clip, read_shown_scene};
use concerto_ecs::{Entity, Query, Res};
use concerto_editor::{
    joint_picker::DocumentBones, preview::PreviewSignals, project::ProjectState,
};
use concerto_foundation::assets::{
    Asset, AssetId,
    content::{ContentAssetHeader, decode_content_asset},
    registry::{AssetEntry, AssetRegistry},
};
use concerto_mesh::Skeleton;

use crate::document::DefinitionDocument;

/// What an entry's clip holds and how much of `skeleton` it drives, or why it could not be read.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryFacts {
    /// The clip that was read.
    pub clip: AssetId,
    /// The skeleton the clip was read against.
    pub skeleton: AssetId,
    /// What the clip holds, or why it could not be read.
    pub read: Result<ClipFacts, String>,
}

pub(crate) type FactsJob = JoinHandle<Vec<EntryFacts>>;

pub(crate) struct ShownSkeleton {
    pub(crate) id: AssetId,
    pub(crate) skeleton: Option<Arc<Skeleton>>,
    pub(crate) error: Option<String>,
}

pub(crate) fn read_bytes<A: Asset>(root: &Path, asset: &AssetEntry) -> anyhow::Result<Vec<u8>> {
    let bytes = asset.read_record(root)?;
    let (header, _) = ContentAssetHeader::read(&bytes)?;
    anyhow::ensure!(
        header.asset_id == asset.id && header.kind == A::name(),
        "Asset identity or type mismatch"
    );
    Ok(bytes)
}

pub(crate) fn decode<A: Asset>(bytes: &[u8]) -> anyhow::Result<A> {
    Ok(decode_content_asset::<A>(bytes)?.1)
}

/// Reads the skeleton `asset` names under `root`, checking its id and its kind.
///
/// # Errors
///
/// Returns an error when the file cannot be read or decoded, or holds another
/// id or kind than `asset` names.
pub fn read_skeleton(root: &Path, asset: &AssetEntry) -> anyhow::Result<Skeleton> {
    decode(&read_bytes::<Skeleton>(root, asset)?)
}

impl ShownSkeleton {
    fn read_shown(id: AssetId, root: &Path, assets: &AssetRegistry) -> Self {
        let mut shown = ShownSkeleton {
            id,
            skeleton: None,
            error: None,
        };
        if id.is_nil() {
            return shown;
        }
        let read = assets
            .get(id)
            .context("The skeleton is not in the project")
            .and_then(|asset| read_skeleton(root, asset));
        match read {
            Ok(skeleton) => shown.skeleton = Some(Arc::new(skeleton)),
            Err(error) => shown.error = Some(format!("{error:#}")),
        }
        shown
    }

    fn scene_of(&mut self, root: &Path, assets: &AssetRegistry) -> ShowClipScene {
        let Some(skeleton) = assets.get(self.id) else {
            return ShowClipScene(None);
        };
        match read_shown_scene(root, Some(skeleton), None, assets) {
            Ok(scene) => ShowClipScene(scene.map(|(_, scene)| scene)),
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                ShowClipScene(None)
            }
        }
    }
}

pub(crate) fn follow_skeleton(
    mut documents: Query<(Entity, &mut DefinitionDocument, &mut DocumentBones)>,
    project: Res<ProjectState>,
    assets: Res<AssetRegistry>,
    mut previews: PreviewSignals,
) {
    let Some(project) = project.project.as_ref() else {
        return;
    };
    for (document, mut state, mut bones) in documents.iter_mut() {
        let id = state.database.skeleton.id();
        if state
            .shown_skeleton
            .as_ref()
            .is_some_and(|shown| shown.id == id)
        {
            continue;
        }
        let mut shown = ShownSkeleton::read_shown(id, &project.root, &assets);
        previews.trigger(document, shown.scene_of(&project.root, &assets));
        bones.0 = shown
            .skeleton
            .as_ref()
            .map(|skeleton| skeleton.names.to_vec());
        state.shown_skeleton = Some(shown);
    }
}

fn read_facts(
    root: &Path,
    asset: Option<AssetEntry>,
    skeleton: Option<&Skeleton>,
) -> Result<ClipFacts, String> {
    let asset = asset.ok_or("The clip is not in the project")?;
    let clip = read_clip(root, &asset).map_err(|error| format!("{error:#}"))?;
    let (skeleton_bones, driven) = skeleton.map_or((0, 0), |skeleton| {
        let driven = skeleton
            .bone_ids
            .iter()
            .filter(|id| clip.get_channels(id).is_some())
            .count();
        (skeleton.bone_ids.len(), driven)
    });
    Ok(ClipFacts {
        skeleton_bones,
        driven,
        ..ClipFacts::of(&clip)
    })
}

impl DefinitionDocument {
    fn unread_clips(&self, skeleton: AssetId) -> Vec<AssetId> {
        let mut unread = Vec::new();
        for entry in &self.database.entries {
            let clip = entry.clip.id();
            let read = self
                .entry_facts
                .iter()
                .any(|facts| facts.clip == clip && facts.skeleton == skeleton);
            if !read && !unread.contains(&clip) {
                unread.push(clip);
            }
        }
        unread
    }
}

fn start_facts_job(
    clips: Vec<(AssetId, Option<AssetEntry>)>,
    skeleton: AssetId,
    shown: Option<Arc<Skeleton>>,
    root: std::path::PathBuf,
) -> FactsJob {
    std::thread::spawn(move || {
        clips
            .into_iter()
            .map(|(clip, asset)| EntryFacts {
                clip,
                skeleton,
                read: read_facts(&root, asset, shown.as_deref()),
            })
            .collect()
    })
}

pub(crate) fn read_entry_facts(
    mut documents: Query<&mut DefinitionDocument>,
    project: Res<ProjectState>,
    assets: Res<AssetRegistry>,
) {
    let Some(project) = project.project.as_ref() else {
        return;
    };
    for mut state in documents.iter_mut() {
        if state
            .facts_job
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && let Some(Ok(read)) = state.facts_job.take().map(JoinHandle::join)
        {
            state.entry_facts.extend(read);
        }
        let skeleton = state.database.skeleton.id();
        if state.facts_job.is_some() {
            continue;
        }
        if state
            .entry_facts
            .iter()
            .any(|facts| facts.skeleton != skeleton)
        {
            state.entry_facts.retain(|facts| facts.skeleton == skeleton);
        }
        let Some(shown) = state
            .shown_skeleton
            .as_ref()
            .filter(|shown| shown.id == skeleton)
            .map(|shown| shown.skeleton.clone())
        else {
            continue;
        };
        let unread = state.unread_clips(skeleton);
        if unread.is_empty() {
            continue;
        }
        let clips = unread
            .into_iter()
            .map(|clip| (clip, assets.get(clip).cloned()))
            .collect();
        state.facts_job = Some(start_facts_job(
            clips,
            skeleton,
            shown,
            project.root.clone(),
        ));
    }
}
