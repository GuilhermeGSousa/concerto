use concerto_foundation::assets::handle::AssetHandle;
use concerto_learned_motion_matching::Freshness;

use crate::fixture::{networks, trained_from, Project};

#[test]
fn a_trained_model_is_fresh_until_its_database_or_its_clips_change() {
    let mut project = Project::new();
    let root = project.content_root();

    let untrained = project.model();
    assert_eq!(
        untrained.freshness(&root, &project.registry),
        Freshness::Untrained
    );

    let key = untrained.training_key(&root, &project.registry).unwrap();
    let model = project.model().with_trained(trained_from(
        key,
        AssetHandle::weak(project.skeleton),
        networks(),
    ));
    assert_eq!(model.freshness(&root, &project.registry), Freshness::Fresh);

    project.save_database(2.0);
    assert_eq!(model.freshness(&root, &project.registry), Freshness::Stale);

    project.registry.remove(project.clip);
    let Freshness::SourceMissing { reason } = model.freshness(&root, &project.registry) else {
        panic!("a model whose clip is not in the registry has no source");
    };
    assert!(
        reason.contains("clip") && reason.contains(&project.clip.simple_hex()),
        "{reason}"
    );
    assert_eq!(
        untrained.freshness(&root, &project.registry),
        Freshness::Untrained
    );
    assert!(untrained.training_key(&root, &project.registry).is_err());
}
