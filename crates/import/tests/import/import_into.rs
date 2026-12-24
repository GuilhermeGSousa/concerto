//! Importing a source from outside the project brings the files it refers to along.
use std::path::{Path, PathBuf};

use concerto_bvh::bvh_importer::BvhSettings;
use concerto_foundation::assets::content::{
    decode_content_asset, resave_content_asset, ContentAssetHeader,
};
use concerto_foundation::assets::registry::{AssetEntry, AssetRegistry};
use concerto_import::config::ContentConfig;
use concerto_import::metadata::{sidecar_path, SourceMetadata};
use concerto_import::{ContentScan, ImportSettings, ImportedSource, StagedSettings};
use concerto_render::assets::texture::{
    Compression, MaxSize, Texture, TextureRole, TextureSettings, TextureSource,
};

fn fixtures(krate: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../{krate}/tests/fixtures"))
        .canonicalize()
        .expect("the fixture directory exists")
}

fn external_gltf() -> PathBuf {
    fixtures("gltf").join("triangle_ext.gltf")
}

fn config() -> ContentConfig {
    ContentConfig::default()
}

fn files_under(root: &Path) -> Vec<String> {
    let mut pending = vec![root.to_path_buf()];
    let mut files = Vec::new();
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).expect("readable directory") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.push(
                    path.strip_prefix(root)
                        .expect("under the root")
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    files.sort();
    files
}

fn gltf_with_buffer_one_folder_up(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir.join("models")).expect("models");
    let text = std::fs::read_to_string(external_gltf())
        .expect("fixture")
        .replace("triangle_ext.bin", "../triangle_ext.bin");
    std::fs::write(dir.join("models/tri.gltf"), text).expect("write gltf");
    std::fs::copy(
        fixtures("gltf").join("triangle_ext.bin"),
        dir.join("triangle_ext.bin"),
    )
    .expect("copy buffer");
    dir.join("models/tri.gltf")
}

fn external_obj(_: &Path, _: &Path) -> PathBuf {
    fixtures("obj").join("unread_texture.obj")
}

fn external(_: &Path, _: &Path) -> PathBuf {
    external_gltf()
}

fn one_folder_up(_: &Path, scratch: &Path) -> PathBuf {
    gltf_with_buffer_one_folder_up(scratch)
}

fn already_in_place(project: &Path, _: &Path) -> PathBuf {
    std::fs::create_dir_all(project.join("assets")).expect("assets");
    for name in ["triangle_ext.gltf", "triangle_ext.bin"] {
        std::fs::copy(
            fixtures("gltf").join(name),
            project.join("assets").join(name),
        )
        .expect("copy");
    }
    project.join("assets/triangle_ext.gltf")
}

fn broken_over_an_old_copy(project: &Path, scratch: &Path) -> PathBuf {
    std::fs::create_dir_all(project.join("assets")).expect("assets");
    std::fs::write(project.join("assets/broken.gltf"), b"old").expect("seed");
    std::fs::write(scratch.join("broken.gltf"), b"not a gltf").expect("write");
    scratch.join("broken.gltf")
}

fn files_outside_content(project: &Path) -> Vec<String> {
    files_under(project)
        .into_iter()
        .filter(|file| !file.starts_with("content/"))
        .collect()
}

struct Copy {
    source: fn(&Path, &Path) -> PathBuf,
    destination: &'static str,
    siblings: &'static [&'static str],
    files: &'static [&'static str],
    content: &'static str,
    sub_asset: &'static str,
}

#[test]
fn a_source_imported_into_the_project_brings_the_files_it_refers_to_and_nothing_else() {
    let cases = [
        Copy {
            source: external,
            destination: "assets/models/tri.gltf",
            siblings: &["assets/models/triangle_ext.bin"],
            files: &[
                "assets/models/tri.gltf",
                "assets/models/tri.gltf.import.toml",
                "assets/models/triangle_ext.bin",
            ],
            content: "content/models/tri/scene.gasset",
            sub_asset: "mesh/0",
        },
        Copy {
            source: external_obj,
            destination: "assets/unread_texture.obj",
            siblings: &["assets/unread_texture.mtl"],
            files: &[
                "assets/unread_texture.mtl",
                "assets/unread_texture.obj",
                "assets/unread_texture.obj.import.toml",
            ],
            content: "content/unread_texture/scene.gasset",
            sub_asset: "scene",
        },
        Copy {
            source: already_in_place,
            destination: "assets/triangle_ext.gltf",
            siblings: &[],
            files: &[
                "assets/triangle_ext.bin",
                "assets/triangle_ext.gltf",
                "assets/triangle_ext.gltf.import.toml",
            ],
            content: "content/triangle_ext/scene.gasset",
            sub_asset: "mesh/0",
        },
    ];
    for case in &cases {
        let scratch = tempfile::tempdir().expect("tempdir");
        let project = tempfile::tempdir().expect("tempdir");
        let source = (case.source)(project.path(), scratch.path());
        let imported = crate::importers()
            .import_source_into(
                &source,
                case.destination,
                project.path(),
                &config(),
                Default::default(),
            )
            .unwrap_or_else(|error| panic!("{}: {error:#}", case.destination));

        assert_eq!(imported.siblings, case.siblings, "{}", case.destination);
        assert_eq!(
            files_outside_content(project.path()),
            case.files,
            "{}",
            case.destination
        );
        assert!(
            imported
                .assets
                .iter()
                .any(|asset| asset.provenance.as_ref().unwrap().sub_asset == case.sub_asset),
            "{}: {:?}",
            case.destination,
            imported.assets
        );
        assert_eq!(
            files_under(&project.path().join("content")),
            [case.content.trim_start_matches("content/")],
            "{}",
            case.destination
        );
        for asset in &imported.assets {
            assert_eq!(asset.address, case.content, "{}", case.destination);
        }
    }
}

struct Refusal {
    case: &'static str,
    source: fn(&Path, &Path) -> PathBuf,
    destination: &'static str,
    left: &'static [&'static str],
}

#[test]
fn an_import_that_cannot_complete_writes_nothing_and_keeps_what_was_there() {
    let cases = [
        Refusal {
            case: "a sibling would land above the project",
            source: one_folder_up,
            destination: "tri.gltf",
            left: &[],
        },
        Refusal {
            case: "a malformed source over an old copy",
            source: broken_over_an_old_copy,
            destination: "assets/broken.gltf",
            left: &["assets/broken.gltf"],
        },
        Refusal {
            case: "a destination above the project",
            source: external,
            destination: "../escaped.gltf",
            left: &[],
        },
    ];
    for case in &cases {
        let scratch = tempfile::tempdir().expect("tempdir");
        let project = tempfile::tempdir().expect("tempdir");
        let source = (case.source)(project.path(), scratch.path());
        let before: Vec<Vec<u8>> = case
            .left
            .iter()
            .map(|file| std::fs::read(project.path().join(file)).expect("seeded"))
            .collect();
        crate::importers()
            .import_source_into(
                &source,
                case.destination,
                project.path(),
                &config(),
                Default::default(),
            )
            .expect_err(case.case);
        assert_eq!(files_under(project.path()), case.left, "{}", case.case);
        for (file, bytes) in case.left.iter().zip(before) {
            assert_eq!(
                std::fs::read(project.path().join(file)).expect("read"),
                bytes,
                "{}",
                case.case
            );
        }
        assert!(
            !project.path().join("../escaped.gltf").exists(),
            "{}",
            case.case
        );
    }
}

#[test]
fn importing_again_keeps_every_asset_id_and_replaces_the_copied_files() {
    let source = tempfile::tempdir().expect("tempdir");
    for name in ["triangle_ext.gltf", "triangle_ext.bin"] {
        std::fs::copy(fixtures("gltf").join(name), source.path().join(name)).expect("copy");
    }
    let project = tempfile::tempdir().expect("tempdir");
    let gltf = source.path().join("triangle_ext.gltf");
    let first = crate::importers()
        .import_source_into(
            &gltf,
            "assets/tri.gltf",
            project.path(),
            &config(),
            Default::default(),
        )
        .expect("first");

    let mut buffer = std::fs::read(source.path().join("triangle_ext.bin")).expect("read");
    buffer[0] ^= 0x01;
    std::fs::write(source.path().join("triangle_ext.bin"), &buffer).expect("write");
    let second = crate::importers()
        .import_source_into(
            &gltf,
            "assets/tri.gltf",
            project.path(),
            &config(),
            Default::default(),
        )
        .expect("second");

    assert_eq!(
        std::fs::read(project.path().join("assets/triangle_ext.bin")).expect("read"),
        buffer,
        "the changed buffer replaces the one copied before"
    );
    assert_eq!(first.assets, second.assets);
}

#[cfg(unix)]
#[test]
fn copies_keep_the_permissions_of_their_sources() {
    use std::os::unix::fs::PermissionsExt;
    let source = tempfile::tempdir().expect("tempdir");
    for name in ["triangle_ext.gltf", "triangle_ext.bin"] {
        let path = source.path().join(name);
        std::fs::copy(fixtures("gltf").join(name), &path).expect("copy");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    }
    let project = tempfile::tempdir().expect("tempdir");
    crate::importers()
        .import_source_into(
            &source.path().join("triangle_ext.gltf"),
            "assets/tri.gltf",
            project.path(),
            &config(),
            Default::default(),
        )
        .expect("the import succeeds");
    for name in ["tri.gltf", "triangle_ext.bin"] {
        let mode = std::fs::metadata(project.path().join("assets").join(name))
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o644, "{name}");
    }
}

fn write_png(path: &Path, shade: u8) -> Vec<u8> {
    image::RgbaImage::from_pixel(8, 8, image::Rgba([shade, 255 - shade, 64, 255]))
        .save(path)
        .expect("write png");
    std::fs::read(path).expect("read png")
}

fn write_material_gltf(dir: &Path, images: usize) {
    let mut materials = vec![
        serde_json::json!({
            "pbrMetallicRoughness": {
                "baseColorTexture": { "index": 0 },
                "metallicRoughnessTexture": { "index": 2 }
            },
            "normalTexture": { "index": 1 }
        }),
        serde_json::json!({ "normalTexture": { "index": 2 } }),
    ];
    if images > 3 {
        materials.push(serde_json::json!({
            "pbrMetallicRoughness": { "baseColorTexture": { "index": 3 } }
        }));
    }
    let gltf = serde_json::json!({
        "asset": { "version": "2.0" },
        "images": (0..images).map(|i| serde_json::json!({ "uri": format!("image{i}.png") })).collect::<Vec<_>>(),
        "textures": (0..images).map(|i| serde_json::json!({ "source": i })).collect::<Vec<_>>(),
        "materials": materials,
    });
    std::fs::write(dir.join("materials.gltf"), gltf.to_string()).expect("write gltf");
}

struct ImportedTexture {
    entry: AssetEntry,
    texture: Texture,
    source: TextureSource,
}

fn imported_texture(project: &Path, imported: &ImportedSource, name: &str) -> ImportedTexture {
    let entry = imported
        .assets
        .iter()
        .find(|asset| asset.provenance.as_ref().unwrap().sub_asset == name)
        .unwrap_or_else(|| panic!("{name} is imported: {:?}", imported.assets))
        .clone();
    let record = entry.read_record(project).expect("record");
    let (_, texture) = decode_content_asset::<Texture>(&record)
        .unwrap_or_else(|error| panic!("{name}: {error:#}"));
    let source = entry
        .read_uncooked::<TextureSource>(project)
        .unwrap_or_else(|error| panic!("{name}: {error:#}"))
        .unwrap_or_else(|| panic!("{name} has a source section"));
    assert_eq!(texture.source, Some(source.summary()), "{name}");
    ImportedTexture {
        entry,
        texture,
        source,
    }
}

const WALK: &str = "HIERARCHY
ROOT Hips
{
	OFFSET 0.0 90.0 0.0
	CHANNELS 6 Xposition Yposition Zposition Zrotation Yrotation Xrotation
	End Site
	{
		OFFSET 0.0 5.0 0.0
	}
}
MOTION
Frames: 2
Frame Time: 0.0333333
0 90 0 0 0 0
1 90 0 10 0 0
";

fn asset_settings(settings: TextureSettings) -> ImportSettings {
    ImportSettings {
        settings: None,
        asset_settings: Some(Box::new(settings)),
    }
}

#[test]
fn typed_settings_reach_their_sidecar_and_texture_settings_survive_reimports() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let project = tempfile::tempdir().expect("tempdir");
    let root = project.path();
    let images: Vec<Vec<u8>> = (0..4)
        .map(|i| write_png(&scratch.path().join(format!("image{i}.png")), 40 * i as u8))
        .collect();
    let picture_path = scratch.path().join("picture.png");
    let picture = write_png(&picture_path, 200);
    write_material_gltf(scratch.path(), 3);
    let gltf = scratch.path().join("materials.gltf");
    let given = TextureSettings::default()
        .with_compression(Compression::Bc7)
        .with_max_size(MaxSize::S1024);

    let image = crate::importers()
        .import_source_into(
            &picture_path,
            "assets/picture.png",
            root,
            &config(),
            asset_settings(given),
        )
        .expect("the image imports");
    let ImportedTexture {
        texture: main,
        source: main_source,
        ..
    } = imported_texture(root, &image, "main");
    assert_eq!(main_source.bytes, picture);
    assert_eq!(main.role, TextureRole::Color);
    assert_eq!(main.settings, given);
    let sidecar =
        std::fs::read_to_string(root.join("assets/picture.png.import.toml")).expect("sidecar");
    assert!(!sidecar.contains("settings"), "{sidecar}");
    let staged = ContentScan::new(root, &config())
        .expect("the project scans")
        .staged_settings(&crate::importers(), &picture_path, "assets/picture.png")
        .expect("the image stages");
    assert_eq!(
        staged
            .asset_settings
            .as_deref()
            .and_then(|settings| settings.downcast_ref::<TextureSettings>()),
        Some(&given)
    );

    let first = crate::importers()
        .import_source_into(
            &gltf,
            "assets/materials.gltf",
            root,
            &config(),
            ImportSettings::default(),
        )
        .expect("the glTF imports");
    for (name, image, role) in [
        ("texture/0", 0, TextureRole::Color),
        ("texture/1_linear", 1, TextureRole::Normal),
        ("texture/2_linear", 2, TextureRole::Data),
    ] {
        let ImportedTexture {
            texture, source, ..
        } = imported_texture(root, &first, name);
        assert_eq!(source.bytes, images[image], "{name}");
        assert_eq!(texture.role, role, "{name}");
        assert_eq!(texture.settings, TextureSettings::default(), "{name}");
    }

    let ImportedTexture {
        entry: normal_entry,
        texture: normal,
        source: normal_source,
    } = imported_texture(root, &first, "texture/1_linear");
    let edited = Texture::imported(
        normal.role,
        normal.settings.with_compression(Compression::Bc7),
        &normal_source,
    );
    let mut registry =
        AssetRegistry::from_content_tree(root, "content", "gasset").expect("registry");
    resave_content_asset(&edited, root, &normal_entry.address, &mut registry).expect("resave");
    write_material_gltf(scratch.path(), 4);
    let second = crate::importers()
        .import_source_into(
            &gltf,
            "assets/materials.gltf",
            root,
            &config(),
            ImportSettings::default(),
        )
        .expect("the glTF imports again");
    let normal = imported_texture(root, &second, "texture/1_linear").texture;
    assert_eq!(normal.settings.compression, Compression::Bc7);
    let added = imported_texture(root, &second, "texture/3");
    assert_eq!(added.texture.settings, TextureSettings::default());
    assert_eq!(added.source.bytes, images[3]);

    let path = root.join(&normal_entry.address);
    let file = std::fs::read(&path).expect("read");
    let (mut header, _) = ContentAssetHeader::read(&file).expect("content asset");
    header.uncooked = None;
    std::fs::write(&path, header.write(b"not a texture").expect("encode")).expect("write");
    let third = crate::importers()
        .import_source_into(
            &gltf,
            "assets/materials.gltf",
            root,
            &config(),
            ImportSettings::default(),
        )
        .expect("a texture that does not decode re-imports");
    let normal = imported_texture(root, &third, "texture/1_linear").texture;
    assert_eq!(normal.settings, TextureSettings::default());

    let mistyped = crate::importers()
        .import_source_into(
            &gltf,
            "assets/materials.gltf",
            root,
            &config(),
            asset_settings(given),
        )
        .expect_err("a glTF has no asset settings");
    assert!(
        format!("{mistyped:#}").contains("NoSettings"),
        "{mistyped:#}"
    );
    let underivable = crate::importers()
        .import_source_into(
            &picture_path,
            "assets/fresh.png",
            root,
            &config(),
            asset_settings(TextureSettings::default().with_compression(Compression::Bc5)),
        )
        .expect_err("settings a colour texture cannot derive in are refused");
    let message = format!("{underivable:#}");
    assert!(message.contains("sRGB"), "{message}");

    let walk = scratch.path().join("walk.bvh");
    std::fs::write(&walk, WALK).expect("write bvh");
    crate::importers()
        .import_source_into(
            &walk,
            "assets/walk.bvh",
            root,
            &config(),
            ImportSettings::default(),
        )
        .expect("the BVH imports");
    let sidecar = sidecar_path(&root.join("assets/walk.bvh"));
    let mut metadata = SourceMetadata::load(&sidecar).expect("sidecar");
    assert!(metadata.settings.is_empty(), "{:?}", metadata.settings);
    metadata.settings = "[events.walk]\nstep = [0.0]\n".parse().expect("events");
    std::fs::write(&sidecar, toml::to_string(&metadata).expect("encode")).expect("write");
    let StagedSettings { mut settings, .. } = ContentScan::new(root, &config())
        .expect("the project scans")
        .staged_settings(&crate::importers(), &walk, "assets/walk.bvh")
        .expect("the BVH stages");
    settings
        .downcast_mut::<BvhSettings>()
        .expect("BVH settings")
        .scale = 0.5;
    crate::importers()
        .import_source_into(
            &walk,
            "assets/walk.bvh",
            root,
            &config(),
            ImportSettings {
                settings: Some(settings),
                asset_settings: None,
            },
        )
        .expect("the BVH imports with its settings");
    let written = SourceMetadata::load(&sidecar).expect("sidecar").settings;
    assert_eq!(written["scale"].as_float(), Some(0.5), "{written:?}");
    assert_eq!(
        written["events"]["walk"]["step"].as_array().map(Vec::len),
        Some(1),
        "{written:?}"
    );

    std::fs::write(
        &sidecar,
        std::fs::read_to_string(&sidecar)
            .expect("sidecar")
            .replace("scale = 0.5", "scale = \"big\""),
    )
    .expect("write");
    let malformed = ContentScan::new(root, &config())
        .expect("the project scans")
        .staged_settings(&crate::importers(), &walk, "assets/walk.bvh")
        .err()
        .expect("an unparsable sidecar does not stage");
    assert!(format!("{malformed:#}").contains("scale"), "{malformed:#}");
}
