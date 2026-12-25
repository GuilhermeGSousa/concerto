use std::ops::Range;

use bytemuck::Zeroable;
use concerto_app::extractor::Extracted;
use concerto_ecs::{
    component::removed::RemovedComponents,
    query::change_detection::{DetectChanges, Mut},
    CommandQueue, Entity, Query, Ref, Res, ResMut,
};
use concerto_foundation::{
    assets::{asset_store::AssetStore, AssetId},
    transform::GlobalTransform,
};
use concerto_lmm::LearnedMotionModel;
use concerto_render::{
    components::{render_entity::RenderEntity, visibility::NotShadowCaster},
    device::RenderDevice,
    queue::RenderQueue,
    render_asset::RenderAssets,
    skin_palette::{PaletteSkinnedInstances, PaletteSkinnedPart, SkinPalettes},
};

use crate::{
    crowd::{CharacterInput, GpuCharacter, GpuCrowds, Room, ACTIVE, FRESH, NO_SEARCH},
    input::{GpuSearch, GpuSkeletonInput},
    model::GpuModel,
    skeleton::GpuSkeleton,
    status::GpuSkeletonStatus,
};

const MAX_SUBSTEPS: u32 = 8;

struct Played<'a> {
    id: AssetId,
    model: Option<&'a GpuModel>,
    crowd: Option<usize>,
}

impl<'a> Played<'a> {
    fn look_up(
        character: &GpuSkeleton,
        models: &AssetStore<LearnedMotionModel>,
        prepared: &'a RenderAssets<GpuModel>,
        crowds: &mut GpuCrowds,
    ) -> Self {
        let id = character.model.id();
        let model = match (prepared.get(&id), models.get(&character.model)) {
            (Some(prepared), Some(model)) if prepared.matches(model) => Some(prepared),
            (Some(_), Some(_)) => {
                crowds.warn_changed(id);
                None
            }
            _ => None,
        };
        Self {
            id,
            model,
            crowd: crowds.index_of(id),
        }
    }
}

struct Seated {
    crowd: usize,
    slot: u32,
    palette: u32,
    flags: u32,
}

struct Shown<'a> {
    character: &'a GpuSkeleton,
    input: &'a GpuSkeletonInput,
    transform: &'a GlobalTransform,
    casts_shadows: bool,
    changed: bool,
    playing: bool,
}

impl Shown<'_> {
    fn write_parts(&self, parts: &mut Vec<PaletteSkinnedPart>) {
        parts.clear();
        parts.extend(self.character.parts.iter().map(|part| PaletteSkinnedPart {
            mesh: part.mesh.id(),
            material: part.material.id(),
            casts_shadows: self.casts_shadows,
        }));
    }

    fn uploaded(&self, rate: f32, seated: &Seated, search: i32) -> CharacterInput {
        let played = self.input.dt * self.input.play_rate;
        let substeps = if played > 0.0 {
            ((played * rate).ceil() as u32).clamp(1, MAX_SUBSTEPS)
        } else {
            0
        };
        CharacterInput {
            world: self.transform.matrix().to_cols_array(),
            dt: self.input.dt,
            substeps,
            substep_seconds: if substeps > 0 {
                played / substeps as f32
            } else {
                0.0
            },
            play_rate: self.input.play_rate,
            blend_halflife: self.character.blend_halflife,
            same_state_tolerance: self.character.same_state_tolerance,
            flags: seated.flags,
            search,
            palette: seated.palette,
            ..CharacterInput::zeroed()
        }
    }
}

struct Seating<'a, 'r, 'w, 'c, 's> {
    crowds: &'a mut GpuCrowds,
    room: Room<'r, 'w>,
    cmd: &'a mut CommandQueue<'c, 's>,
}

impl Seating<'_, '_, '_, '_, '_> {
    fn seat(
        &mut self,
        mirror: Entity,
        played: &mut Played,
        model: Option<&GpuModel>,
        held: Option<Mut<GpuCharacter>>,
        palette: &mut Option<Range<u32>>,
    ) -> Option<Seated> {
        let kept = held
            .as_ref()
            .filter(|held| held.model == played.id)
            .map(|held| held.slot);
        if let (Some(_), Some(slot), Some(palette), Some(crowd)) =
            (model, kept, palette.as_ref(), played.crowd)
        {
            return Some(Seated {
                crowd,
                slot,
                palette: palette.start,
                flags: ACTIVE,
            });
        }

        if let Some(palette) = palette.take() {
            self.room.free(palette);
        }
        let seat = model.and_then(|model| self.crowds.admit(played.id, model, &mut self.room));
        match (held, &seat) {
            (Some(mut held), Some(seat)) => {
                self.crowds.free(**held);
                **held = GpuCharacter {
                    model: played.id,
                    slot: seat.slot,
                };
            }
            (None, Some(seat)) => self.cmd.insert(
                GpuCharacter {
                    model: played.id,
                    slot: seat.slot,
                },
                mirror,
            ),
            (Some(_), None) => self.cmd.remove::<GpuCharacter>(mirror),
            (None, None) => {}
        }
        let seat = seat?;
        played.crowd = Some(seat.crowd);
        let seated = Seated {
            crowd: seat.crowd,
            slot: seat.slot,
            palette: seat.palette.start,
            flags: ACTIVE | FRESH,
        };
        *palette = Some(seat.palette);
        Some(seated)
    }

    fn search(&mut self, shown: &Shown, seated: &Seated) -> i32 {
        let trajectory = match shown.input.search {
            GpuSearch::Trajectory => Some(shown.input.query.as_slice()),
            GpuSearch::Current => None,
            GpuSearch::None => return NO_SEARCH,
        };
        if seated.flags & FRESH != 0 {
            return NO_SEARCH;
        }
        self.crowds.search(seated.crowd, seated.slot, trajectory)
    }

    fn show(
        &mut self,
        mirror: Entity,
        shown: &Shown,
        played: &mut Played,
        held: Option<Mut<GpuCharacter>>,
        instances: Option<Mut<PaletteSkinnedInstances>>,
    ) {
        let model = played.model.filter(|_| shown.playing);
        let seated = match instances {
            Some(mut instances) => {
                let seated = self.seat(mirror, played, model, held, &mut instances.palette);
                instances.transform = shown.transform.matrix();
                let shadows_changed = instances
                    .parts
                    .first()
                    .is_some_and(|part| part.casts_shadows != shown.casts_shadows);
                if shown.changed || shadows_changed {
                    shown.write_parts(&mut instances.parts);
                }
                seated
            }
            None => {
                let mut palette = None;
                let seated = self.seat(mirror, played, model, held, &mut palette);
                let mut parts = Vec::new();
                shown.write_parts(&mut parts);
                self.cmd.insert(
                    PaletteSkinnedInstances {
                        palette,
                        transform: shown.transform.matrix(),
                        parts,
                    },
                    mirror,
                );
                seated
            }
        };
        if let (Some(seated), Some(model)) = (seated, model) {
            let search = self.search(shown, &seated);
            self.crowds.write(
                seated.crowd,
                seated.slot,
                shown.uploaded(model.rate, &seated, search),
            );
        }
    }
}

pub(crate) fn extract_gpu_skeletons(
    characters: Extracted<
        Query<(
            Ref<GpuSkeleton>,
            Ref<GpuSkeletonStatus>,
            &GpuSkeletonInput,
            &GlobalTransform,
            &RenderEntity,
            Option<&NotShadowCaster>,
        )>,
    >,
    mut removed: Extracted<RemovedComponents<GpuSkeleton>>,
    render_entities: Extracted<Query<&RenderEntity>>,
    models: Extracted<Res<AssetStore<LearnedMotionModel>>>,
    mut mirrors: Query<(
        Option<&mut GpuCharacter>,
        Option<&mut PaletteSkinnedInstances>,
    )>,
    prepared: Res<RenderAssets<GpuModel>>,
    mut crowds: ResMut<GpuCrowds>,
    mut palettes: Option<ResMut<SkinPalettes>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut cmd: CommandQueue,
) {
    crowds.begin_frame();
    let mut seating = Seating {
        crowds: &mut crowds,
        room: Room {
            palettes: &mut palettes,
            device: &device,
            queue: &queue,
        },
        cmd: &mut cmd,
    };
    let mut played: Option<Played> = None;
    for (character, status, input, transform, render_entity, not_shadow_caster) in characters.iter()
    {
        seating.crowds.warn_unsupported();
        let Some((held, instances)) = mirrors.get_entity_mut(**render_entity) else {
            continue;
        };
        let id = character.model.id();
        if played.as_ref().is_none_or(|played| played.id != id) {
            played = Some(Played::look_up(
                &character,
                &models,
                &prepared,
                seating.crowds,
            ));
        }
        let Some(played) = played.as_mut() else {
            continue;
        };
        let shown = Shown {
            character: &character,
            input,
            transform,
            casts_shadows: not_shadow_caster.is_none(),
            changed: character.is_changed() || status.is_changed(),
            playing: *status == GpuSkeletonStatus::Playing,
        };
        seating.show(**render_entity, &shown, played, held, instances);
    }
    seating.crowds.upload(&queue);

    for entity in removed.read() {
        if characters.contains_entity(entity) {
            continue;
        }
        if let Some(render_entity) = render_entities.get_entity(entity) {
            cmd.remove::<GpuCharacter>(**render_entity);
            cmd.remove::<PaletteSkinnedInstances>(**render_entity);
        }
    }
}
