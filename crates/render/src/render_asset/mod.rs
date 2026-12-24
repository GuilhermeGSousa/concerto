/// The GPU form of a mesh.
pub mod render_mesh;
/// The GPU form of a texture, and textures cameras draw into.
pub mod render_texture;
/// The window surface and the texture the frame is drawn into.
pub mod render_window;

use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use concerto_app::{extractor::Extracted, plugins::Plugin, schedule_groups::Extract, App};
use concerto_ecs::{
    resource::{Res, ResMut, Resource},
    system::input::{StaticSystemInput, SystemInput, SystemInputData},
    IntoSystemConfig, SystemSet,
};
use concerto_foundation::assets::{asset_store::AssetStore, Asset, AssetId};

/// Why [`RenderAsset::prepare_asset`] gave no GPU asset.
pub enum AssetPreparationError {
    /// Something the asset needs is not prepared yet; it is tried again next frame.
    NotReady,
}

/// The GPU form of a main-world asset, prepared once in the render world for each asset in its
/// [`AssetStore`] and kept in [`RenderAssets`].
pub trait RenderAsset: Send + Sync + Sized + 'static {
    /// The main-world asset it is prepared from.
    type SourceAsset: Asset;
    /// The render-world system inputs preparation reads, such as the device.
    type PreparationParams: SystemInput;

    /// The GPU form of the asset `id`, `source_asset`.
    ///
    /// # Errors
    ///
    /// Returns [`AssetPreparationError::NotReady`] when the asset cannot be
    /// prepared yet, such as when a texture it binds is not prepared; it is
    /// tried again next frame.
    fn prepare_asset(
        id: AssetId,
        source_asset: &Self::SourceAsset,
        params: &mut SystemInputData<Self::PreparationParams>,
    ) -> Result<Self, AssetPreparationError>;

    /// The bytes preparing `source` uploads, counted against [`RenderAssetBytesPerFrame`].
    ///
    /// An asset that returns `None` is never deferred.
    fn byte_len(_source: &Self::SourceAsset) -> Option<usize> {
        None
    }
}

/// The most bytes of render assets prepared in one frame; `None` prepares everything at once.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderAssetBytesPerFrame {
    /// The byte budget, or `None` for no limit.
    pub max_bytes: Option<usize>,
}

/// The render world's count of the bytes prepared this frame against [`RenderAssetBytesPerFrame`].
#[derive(Resource, Default)]
pub struct RenderAssetBytesPerFrameLimiter {
    max_bytes: Option<usize>,
    bytes_written: AtomicUsize,
    prepared: AtomicBool,
    deferred: AtomicBool,
}

impl RenderAssetBytesPerFrameLimiter {
    fn reset(&mut self, max_bytes: Option<usize>) {
        self.max_bytes = max_bytes;
        *self.bytes_written.get_mut() = 0;
        *self.prepared.get_mut() = false;
        *self.deferred.get_mut() = false;
    }

    fn exhausted(&self) -> bool {
        let Some(max_bytes) = self.max_bytes else {
            return false;
        };
        if self.bytes_written.load(Ordering::Relaxed) >= max_bytes {
            self.deferred.store(true, Ordering::Relaxed);
            return true;
        }
        false
    }

    fn write(&self, bytes: usize) {
        self.bytes_written.fetch_add(bytes, Ordering::Relaxed);
    }

    fn settled(&self) -> bool {
        !self.prepared.load(Ordering::Relaxed) && !self.deferred.load(Ordering::Relaxed)
    }
}

/// The set in [`Extract`] that holds every `prepare_render_asset` system.
#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
pub struct PrepareRenderAssets;

pub(crate) fn extract_render_asset_bytes_per_frame(
    budget: Extracted<Option<Res<RenderAssetBytesPerFrame>>>,
    mut limiter: ResMut<RenderAssetBytesPerFrameLimiter>,
) {
    let max_bytes = (*budget).as_ref().and_then(|budget| budget.max_bytes);
    limiter.reset(max_bytes);
}

pub(crate) fn register_render_asset_budget(app: &mut App) {
    if app.get_resource::<RenderAssetBytesPerFrame>().is_none() {
        app.insert_resource(RenderAssetBytesPerFrame::default());
    }
    app.render_mut()
        .insert_resource(RenderAssetBytesPerFrameLimiter::default());
    app.add_render_system(
        Extract,
        extract_render_asset_bytes_per_frame.before(PrepareRenderAssets),
    );
}

/// Whether the last frame of `app` prepared no render asset and deferred none; `true` without the render plugin.
pub fn render_assets_settled(app: &App) -> bool {
    let Some(limiter) = app
        .render()
        .get_resource::<RenderAssetBytesPerFrameLimiter>()
    else {
        return true;
    };
    limiter.settled()
}

pub(crate) fn prepare_render_asset<A: RenderAsset>(
    mut params: StaticSystemInput<<A as RenderAsset>::PreparationParams>,
    asset_store: Extracted<Res<AssetStore<A::SourceAsset>>>,
    mut render_assets: ResMut<RenderAssets<A>>,
    limiter: Option<Res<RenderAssetBytesPerFrameLimiter>>,
) {
    let limiter = limiter.as_deref();
    for (asset_id, asset) in asset_store.into_iter() {
        if render_assets.contains(asset_id) {
            continue;
        }

        let bytes = A::byte_len(asset);
        if let (Some(limiter), Some(_)) = (limiter, bytes) {
            if limiter.exhausted() {
                continue;
            }
        }

        let prepared_asset = A::prepare_asset(*asset_id, asset, &mut params);

        if let Ok(prepared_asset) = prepared_asset {
            if let Some(limiter) = limiter {
                limiter.prepared.store(true, Ordering::Relaxed);
                if let Some(bytes) = bytes {
                    limiter.write(bytes);
                }
            }
            render_assets.insert(*asset_id, prepared_asset)
        }
    }
}

/// The prepared GPU form of every asset of one kind, by asset id, in the render world.
#[derive(Resource)]
pub struct RenderAssets<A: RenderAsset + 'static>(HashMap<AssetId, A>);

impl<A: RenderAsset + 'static> RenderAssets<A> {
    /// Creates an empty map.
    pub fn new() -> Self {
        RenderAssets(HashMap::new())
    }

    /// Stores the GPU form of asset `id`, replacing any before it.
    pub fn insert(&mut self, id: AssetId, asset: A) {
        self.0.insert(id, asset);
    }

    /// Removes and returns the GPU form of asset `id`, if it was prepared.
    pub fn remove(&mut self, id: &AssetId) -> Option<A> {
        self.0.remove(id)
    }

    /// Returns the GPU form of asset `id`, or `None` until it is prepared.
    pub fn get(&self, id: &AssetId) -> Option<&A> {
        self.0.get(id)
    }

    /// Whether asset `id` is prepared.
    pub fn contains(&self, id: &AssetId) -> bool {
        self.0.contains_key(id)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &A> {
        self.0.values()
    }
}

impl<A: RenderAsset + 'static> Default for RenderAssets<A> {
    fn default() -> Self {
        Self::new()
    }
}

/// Prepares the GPU form `A` of every [`RenderAsset::SourceAsset`] each frame, within the
/// [`RenderAssetBytesPerFrame`] budget, and keeps it in [`RenderAssets<A>`].
pub struct RenderAssetPlugin<A: RenderAsset> {
    _marker: std::marker::PhantomData<A>,
}

impl<A: RenderAsset> RenderAssetPlugin<A> {
    /// Creates the plugin.
    pub fn new() -> Self {
        RenderAssetPlugin {
            _marker: std::marker::PhantomData,
        }
    }
}

impl<A: RenderAsset> Default for RenderAssetPlugin<A> {
    fn default() -> Self {
        Self::new()
    }
}

impl<A: RenderAsset + 'static> Plugin for RenderAssetPlugin<A> {
    fn build(&self, app: &mut App) {
        app.render_mut().insert_resource(RenderAssets::<A>::new());
        app.add_render_system(
            Extract,
            prepare_render_asset::<A>.in_set(PrepareRenderAssets),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Serialize, serde::Deserialize)]
    struct Payload(Option<usize>, bool);

    impl Asset for Payload {
        fn name() -> &'static str {
            "Payload"
        }
    }

    struct Uploaded;

    impl RenderAsset for Uploaded {
        type SourceAsset = Payload;
        type PreparationParams = ();

        fn prepare_asset(
            _id: AssetId,
            source_asset: &Self::SourceAsset,
            _params: &mut SystemInputData<Self::PreparationParams>,
        ) -> Result<Self, AssetPreparationError> {
            if source_asset.1 {
                return Err(AssetPreparationError::NotReady);
            }
            Ok(Uploaded)
        }

        fn byte_len(source: &Self::SourceAsset) -> Option<usize> {
            source.0
        }
    }

    fn app(max_bytes: Option<usize>, sizes: &[Option<usize>]) -> App {
        app_of(
            max_bytes,
            sizes.iter().map(|&size| Payload(size, false)).collect(),
        )
    }

    fn app_of(max_bytes: Option<usize>, payloads: Vec<Payload>) -> App {
        let mut app = App::new();
        app.set_extract_fn(concerto_app::extractor::extract);
        register_render_asset_budget(&mut app);
        app.register_plugin(RenderAssetPlugin::<Uploaded>::new());
        let mut store = AssetStore::<Payload>::new();
        for payload in payloads {
            store.insert(AssetId::new(), payload);
        }
        app.insert_resource(store)
            .insert_resource(RenderAssetBytesPerFrame { max_bytes });
        app.finish_plugin_build();
        app
    }

    fn prepared(app: &App) -> usize {
        app.render()
            .get_resource::<RenderAssets<Uploaded>>()
            .unwrap()
            .0
            .len()
    }

    fn deferred(app: &App) -> bool {
        app.render()
            .get_resource::<RenderAssetBytesPerFrameLimiter>()
            .unwrap()
            .deferred
            .load(Ordering::Relaxed)
    }

    struct Budget {
        case: &'static str,
        max_bytes: Option<usize>,
        payloads: Vec<Payload>,
        prepared: &'static [usize],
        deferred: &'static [bool],
    }

    fn sized(sizes: &[Option<usize>]) -> Vec<Payload> {
        sizes.iter().map(|&size| Payload(size, false)).collect()
    }

    #[test]
    fn a_frame_prepares_assets_until_one_crosses_the_byte_budget_and_defers_the_rest() {
        let mut failing: Vec<Payload> = (0..20).map(|_| Payload(Some(10), true)).collect();
        failing.push(Payload(Some(4), false));
        let cases = [
            Budget {
                case: "the asset that crosses the budget gets through",
                max_bytes: Some(10),
                payloads: sized(&[Some(4); 4]),
                prepared: &[3, 4],
                deferred: &[true, false],
            },
            Budget {
                case: "an asset larger than the budget",
                max_bytes: Some(10),
                payloads: sized(&[Some(100)]),
                prepared: &[1],
                deferred: &[false],
            },
            Budget {
                case: "assets that fail to prepare use none of it",
                max_bytes: Some(10),
                payloads: failing,
                prepared: &[1],
                deferred: &[false],
            },
        ];
        for case in cases {
            let mut app = app_of(case.max_bytes, case.payloads);
            for (frame, (&count, &deferral)) in case.prepared.iter().zip(case.deferred).enumerate()
            {
                app.update();
                assert_eq!(prepared(&app), count, "{} frame {frame}", case.case);
                assert_eq!(deferred(&app), deferral, "{} frame {frame}", case.case);
            }
        }
    }

    #[test]
    fn render_assets_settle_after_a_frame_that_prepared_and_deferred_nothing() {
        let mut app = app(Some(10), &[Some(4); 4]);

        app.update();
        assert!(!render_assets_settled(&app));
        app.update();
        assert!(!render_assets_settled(&app));
        app.update();
        assert!(render_assets_settled(&app));
    }
}
