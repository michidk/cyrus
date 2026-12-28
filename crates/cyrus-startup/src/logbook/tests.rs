//! Tests for `logbook`.
use super::*;
fn standalone_asset_app(files: &[(String, Vec<u8>)], menu_first: bool) -> App {
    use bevy::asset::io::{
        AssetSourceBuilder,
        memory::{Dir, MemoryAssetReader},
    };
    let directory = Dir::default();
    for (path, bytes) in files {
        directory.insert_asset(std::path::Path::new(path), bytes.clone());
    }
    let mut app = App::new();
    app.register_asset_source(
        "cache",
        AssetSourceBuilder::new(move || {
            Box::new(MemoryAssetReader {
                root: directory.clone(),
            })
        }),
    )
    .add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        bevy::state::app::StatesPlugin,
    ))
    .init_state::<AppState>()
    .init_asset::<Image>();
    if menu_first {
        super::super::menu::register(&mut app);
    }
    app.add_plugins(LogbookPlugin);
    app.world_mut()
        .resource_mut::<NextState<AppState>>()
        .set(AppState::InGame);
    app.update();
    app
}

#[test]
fn standalone_logbook_requests_typed_menu_and_reports_invalid_cache_without_panicking() {
    let mut app = standalone_asset_app(
        &[("menu/book.menu".into(), b"invalid menu".to_vec())],
        false,
    );
    let handle = app.world().resource::<Artwork>().menu.clone();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        app.update();
        if let Some(bevy::asset::LoadState::Failed(error)) = app
            .world()
            .resource::<AssetServer>()
            .get_load_state(&handle)
        {
            assert!(error.to_string().contains("menu/book.menu"), "{error}");
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "typed menu load did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn installed_standalone_logbook_loads_menu_and_shared_registration_preserves_it() {
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let install = match cyrus_assets::install::GameInstall::open(&root) {
        Ok(install) => install,
        Err(error) => return eprintln!("skipped: no install ({error})"),
    };
    let source = cyrus_assets::native::Files::open(&install).unwrap();
    let mut files = cyrus_assets::game::prepare(&source, "menu/book.menu").unwrap();
    files.extend(cyrus_assets::game::prepare(&source, "logbook/reader.logbook").unwrap());
    let files = files.into_iter().collect::<Vec<_>>();
    for menu_first in [false, true] {
        let mut app = standalone_asset_app(&files, menu_first);
        let handle = app.world().resource::<Artwork>().menu.clone();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            app.update();
            if app
                .world()
                .resource::<Assets<MenuAsset>>()
                .get(&handle)
                .is_some()
                && app.world().resource::<LogbookScreen>().ready
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "standalone artwork load did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(
            app.world()
                .resource::<Assets<MenuAsset>>()
                .get(&handle)
                .unwrap()
                .version,
            cyrus_assets::menu::MENU_VERSION
        );
        if !menu_first {
            super::super::menu::register(&mut app);
        }
        super::super::menu::register_assets(&mut app);
        assert!(
            app.world()
                .resource::<Assets<MenuAsset>>()
                .get(&handle)
                .is_some()
        );
    }
}

#[test]
fn installed_reader_publishes_scrolls_when_mesh_assets_arrive_after_paper() {
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let install = match cyrus_assets::install::GameInstall::open(&root) {
        Ok(install) => install,
        Err(error) => return eprintln!("skipped: no install ({error})"),
    };
    let source = cyrus_assets::native::Files::open(&install).unwrap();
    let files = cyrus_assets::game::prepare(&source, "logbook/reader.logbook").unwrap();
    let mut app = standalone_asset_app(&files.into_iter().collect::<Vec<_>>(), false);
    {
        let mut screen = app.world_mut().resource_mut::<LogbookScreen>();
        screen.book = Some(cyrus_script::logbook::Logbook::new(&["0,A".into()]).unwrap());
        screen.open = true;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        app.update();
        let page = app
            .world_mut()
            .query_filtered::<&ImageNode, With<Page>>()
            .single(app.world())
            .unwrap()
            .image
            .clone();
        if app.world().resource::<Assets<Image>>().get(&page).is_some() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "reader paper did not load"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(
        app.world_mut().query::<&Mesh3d>().iter(app.world()).count(),
        0
    );
    app.init_asset::<Mesh>()
        .init_asset::<super::super::view3d::LitMaterial>();
    app.update();
    let meshes = app.world_mut().query::<&Mesh3d>().iter(app.world()).count();
    eprintln!("reader installed scroll mesh publication after 3D admission: {meshes}");
    assert!(
        meshes > 0,
        "reader must publish installed scrolls after 3D assets arrive"
    );
    app.update();
    assert_eq!(
        app.world_mut().query::<&Mesh3d>().iter(app.world()).count(),
        meshes
    );
}

#[test]
fn installed_reader_publication_preserves_opaque_glyph_alpha_boundary() {
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let Ok(install) = cyrus_assets::install::GameInstall::open(&root) else {
        eprintln!("skipped: no install (reader alpha boundary)");
        return;
    };
    let source = cyrus_assets::native::Files::open(&install).unwrap();
    let mut files = cyrus_assets::game::prepare(&source, "menu/book.menu").unwrap();
    files.extend(cyrus_assets::game::prepare(&source, "logbook/reader.logbook").unwrap());
    let mut artwork: LogbookArtwork =
        serde_json::from_slice(&files["logbook/reader.logbook"]).unwrap();
    for alpha in [254, 253, 255] {
        artwork.styles[0].as_mut().unwrap().alpha = alpha;
        files.insert(
            "logbook/reader.logbook".into(),
            serde_json::to_vec(&artwork).unwrap(),
        );
        let mut app = standalone_asset_app(&files.clone().into_iter().collect::<Vec<_>>(), false);
        {
            let mut screen = app.world_mut().resource_mut::<LogbookScreen>();
            screen.book = Some(cyrus_script::logbook::Logbook::new(&["0,A".into()]).unwrap());
            screen.open = true;
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let data = loop {
            app.update();
            let handle = app
                .world_mut()
                .query_filtered::<&ImageNode, With<Page>>()
                .single(app.world())
                .unwrap()
                .image
                .clone();
            if let Some(image) = app.world().resource::<Assets<Image>>().get(&handle) {
                break image.data.as_ref().unwrap().clone();
            }
            assert!(
                std::time::Instant::now() < deadline,
                "reader publication timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        let style = artwork.styles[0].unwrap();
        let font = &artwork.fonts[style.font];
        let mut checked = 0;
        font.draw_char(b'A', [30, 70], |x, y, index| {
            let at = (y as usize * 640 + x as usize) * 4;
            let colour = scale_colour(font.colour(index), style.scale);
            let expected = if alpha >= 254 {
                colour
            } else {
                std::array::from_fn(|c| {
                    ((u32::from(colour[c]) * u32::from(alpha)
                        + u32::from(artwork.paper.rgba[at + c].saturating_sub(1))
                            * u32::from(255 - alpha)
                        + 127)
                        / 255) as u8
                })
            };
            assert_eq!(
                &data[at..at + 3],
                &reader_framebuffer(expected, x as u32, y as u32),
                "published reader alpha {alpha}, pixel {x},{y}"
            );
            checked += 1;
        });
        assert!(checked > 0);
        eprintln!("reader alpha {alpha}: {checked} published installed glyph pixels exact");
    }
}

#[test]
fn installed_reader_paper_retains_world_fog() {
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let Ok(install) = cyrus_assets::install::GameInstall::open(&root) else {
        eprintln!("skipped: no install (reader world fog)");
        return;
    };
    let source = cyrus_assets::native::Files::open(&install).unwrap();
    let files = cyrus_assets::game::prepare(&source, "logbook/reader.logbook").unwrap();
    let artwork: LogbookArtwork = serde_json::from_slice(&files["logbook/reader.logbook"]).unwrap();
    let book = cyrus_script::logbook::Logbook::new(&[]).unwrap();
    let paper = paint_paper(&artwork, &book, [200, 190, 250]);
    // Original ISLAND reader pixels, outside the scrolls and lettering.
    for (x, y, expected) in [
        (40, 120, [247, 203, 123, 255]),
        (48, 120, [222, 174, 140, 255]),
        (71, 120, [231, 178, 140, 255]),
    ] {
        assert_eq!(paper.get_pixel(x, y).0, expected, "reader pixel {x},{y}");
    }
}

#[test]
fn installed_reader_publishes_paper_with_ordered_framebuffer_precision() {
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let Ok(install) = cyrus_assets::install::GameInstall::open(&root) else {
        eprintln!("skipped: no install (reader framebuffer)");
        return;
    };
    let source = cyrus_assets::native::Files::open(&install).unwrap();
    let mut files = cyrus_assets::game::prepare(&source, "menu/book.menu").unwrap();
    files.extend(cyrus_assets::game::prepare(&source, "logbook/reader.logbook").unwrap());
    let mut artwork: LogbookArtwork =
        serde_json::from_slice(&files["logbook/reader.logbook"]).unwrap();
    for pixel in artwork.paper.rgba.as_chunks_mut::<4>().0 {
        pixel.copy_from_slice(&[252, 212, 140, 255]);
    }
    files.insert(
        "logbook/reader.logbook".into(),
        serde_json::to_vec(&artwork).unwrap(),
    );
    let mut app = standalone_asset_app(&files.into_iter().collect::<Vec<_>>(), false);
    {
        let mut screen = app.world_mut().resource_mut::<LogbookScreen>();
        screen.book = Some(cyrus_script::logbook::Logbook::new(&[]).unwrap());
        screen.open = true;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        app.update();
        let handle = app
            .world_mut()
            .query_filtered::<&ImageNode, With<Page>>()
            .single(app.world())
            .unwrap()
            .image
            .clone();
        if let Some(image) = app.world().resource::<Assets<Image>>().get(&handle) {
            let data = image.data.as_ref().unwrap();
            // Published storage rule at thresholds 0, 8, 12 and 4.
            for (x, y, expected) in [
                (0, 0, [247, 211, 132, 255]),
                (1, 0, [255, 211, 140, 255]),
                (0, 1, [255, 211, 140, 255]),
                (1, 1, [247, 211, 140, 255]),
            ] {
                let at = (y * 640 + x) * 4;
                assert_eq!(&data[at..at + 4], &expected, "stored reader pixel {x},{y}");
            }
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "reader publication timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn entry_display_wraps_a_copy_and_counts_the_cursor_without_replacing_controls() {
    let text = "ABCDEFGHIJKLM ";
    assert_eq!(entry_display(text, false), text);
    assert_eq!(entry_display(text, true), "ABCDEFGHIJKLM\n_");
    assert_eq!(text, "ABCDEFGHIJKLM ");
    assert_eq!(entry_display("F\u{b}G\rH", true), "F\u{b}G\rH_");
    assert_eq!(
        entry_display(&"A".repeat(64), true),
        format!("{}_", "A".repeat(64))
    );
    assert_eq!(
        entry_display("ABCDEFGHIJKLM NOPQRSTUVWXYZ ABCDEFGHIJKLM N", false),
        "ABCDEFGHIJKLM\nNOPQRSTUVWXYZ\nABCDEFGHIJKLM\nN"
    );
}

#[test]
fn entry_painter_places_text_and_cursor_and_restores_the_reader() {
    let font = cyrus_text::Font {
        start: 32,
        line_height: 8,
        glyphs: vec![
            cyrus_text::Glyph {
                enabled: true,
                width: 1,
                height: 1,
                offset: [0, 0],
                pixels: vec![1],
            };
            96
        ],
        palette: vec![[0; 3], [63; 3]],
    };
    let artwork = ConfirmationArtwork {
        picture: cyrus_assets::menu::MenuPicture {
            width: 2,
            height: 2,
            rgba: vec![0; 16],
        },
        font,
        styles: [[128, 255], [255, 255]],
    };
    let background = RgbaImage::from_pixel(640, 480, image::Rgba([100, 100, 100, 255]));
    let mut entry = background.clone();
    paint_entry(&mut entry, &artwork, "A", true);
    assert_eq!(entry.get_pixel(200, 200).0, [252, 252, 252, 255]);
    assert_eq!(entry.get_pixel(202, 200).0, [252, 252, 252, 255]);
    assert_eq!(entry.get_pixel(311, 170).0, [126, 126, 126, 255]);
    assert_eq!(entry.get_pixel(177, 142).0, [56, 56, 56, 255]);
    assert_eq!(entry.get_pixel(178, 142).0, [100, 100, 100, 255]);
    let mut hidden = background.clone();
    paint_entry(&mut hidden, &artwork, "A", false);
    assert_eq!(hidden.get_pixel(202, 200).0, [100, 100, 100, 255]);
    assert_eq!(hidden.get_pixel(201, 201).0, [22, 22, 22, 255]);
    assert_eq!(hidden.get_pixel(202, 202).0, [100, 100, 100, 255]);
    let mut controls = background.clone();
    paint_entry(&mut controls, &artwork, "F\u{b}GH", false);
    let mut plain = background.clone();
    paint_entry(&mut plain, &artwork, "FGH", false);
    assert_eq!(controls, plain);
    let mut carriage_return = background.clone();
    paint_entry(&mut carriage_return, &artwork, "H\rI", false);
    assert_eq!(carriage_return.get_pixel(200, 200).0, [252, 252, 252, 255]);
    assert_eq!(carriage_return.get_pixel(202, 200).0, [100, 100, 100, 255]);
    assert_eq!(carriage_return.get_pixel(203, 200).0, [252, 252, 252, 255]);
    assert_eq!(background.get_pixel(175, 140).0, [100, 100, 100, 255]);
    let mut wide = artwork;
    wide.font.glyphs[usize::from(b'A' - b' ')].width = 14;
    wide.font.glyphs[usize::from(b'A' - b' ')].pixels = vec![1; 14];
    let mut wrapped = background.clone();
    paint_entry(&mut wrapped, &wide, &"A".repeat(64), false);
    for y in [200, 208, 216, 224] {
        assert_eq!(wrapped.get_pixel(200, y).0, [252, 252, 252, 255]);
        assert_eq!(wrapped.get_pixel(438, y).0, [252, 252, 252, 255]);
        assert_eq!(wrapped.get_pixel(440, y).0, [100, 100, 100, 255]);
    }
    wide.font.glyphs[usize::from(b'A' - b' ')].width = 249;
    wide.font.glyphs[usize::from(b'A' - b' ')].pixels = vec![1; 249];
    let mut carriage_return_wrap = background.clone();
    paint_entry(&mut carriage_return_wrap, &wide, "A\r\rB", false);
    assert_eq!(
        carriage_return_wrap.get_pixel(200, 208).0,
        [100, 100, 100, 255]
    );
    assert_eq!(
        carriage_return_wrap.get_pixel(201, 208).0,
        [252, 252, 252, 255]
    );
}

#[test]
fn installed_entry_painter_uses_portable_menu_artwork() {
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let install = match cyrus_assets::install::GameInstall::open(&root) {
        Ok(install) => install,
        Err(error) => return eprintln!("skipped: no install ({error})"),
    };
    let source = cyrus_assets::native::Files::open(&install).unwrap();
    let files = cyrus_assets::game::prepare(&source, "menu/book.menu").unwrap();
    let menu: MenuAsset = serde_json::from_slice(&files["menu/book.menu"]).unwrap();
    menu.validate().unwrap();
    let background = std::env::var_os("CYRUS_LOGBOOK_ENTRY_BACKGROUND").map_or_else(
        || RgbaImage::from_pixel(640, 480, image::Rgba([100, 100, 100, 255])),
        |path| image::open(path).unwrap().into_rgba8(),
    );
    assert_eq!(background.dimensions(), (640, 480));
    for (name, text) in [
        ("empty", ""),
        ("ac", "AC"),
        ("de", "DE"),
        ("vt", "F\u{b}G"),
        ("cr", "H\rI"),
        ("fg", "FG"),
        ("hi", "HI"),
        (
            "boundary",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAB",
        ),
    ] {
        for cursor in [false, true] {
            let mut pixels = background.clone();
            paint_entry(&mut pixels, &menu.confirmation, text, cursor);
            assert_ne!(pixels, background);
            assert_eq!(pixels.get_pixel(0, 0), background.get_pixel(0, 0));
            // Optional exact painter output for retained original-dialog comparisons.
            if let Some(directory) = std::env::var_os("CYRUS_LOGBOOK_ENTRY_CAPTURES") {
                pixels
                    .save(std::path::Path::new(&directory).join(format!("{name}-{cursor}.png")))
                    .unwrap();
            }
        }
    }
}

#[test]
fn glyph_colour_scales_by_the_constant_factor() {
    assert_eq!(scale_colour([220, 164, 132], 255), [220, 164, 132]);
    assert_eq!(scale_colour([220, 164, 132], 125), [108, 80, 65]);
    assert_eq!(scale_colour([4, 4, 4], 0), [0, 0, 0]);
}
#[test]
fn reader_light_sums_ambient_directional_and_local_terms_and_clamps() {
    // Far from both local lights and facing away from the directional light, only the ambient
    // level and the face brightness byte remain.
    let far = [0.0, 0.0, 100_000.0];
    assert_eq!(reader_light(far, [0.0, 0.0, 1.0], 0), 64.0);
    assert_eq!(reader_light(far, [0.0, 0.0, 1.0], 20), 84.0);
    // Facing the directional light: 64 + 255 * 16000 / |(11313, 11313, 16000)| (about 244.3),
    // and 255 once a face brightness byte pushes it past the clamp.
    let expected =
        64.0 + 255.0 * 16000.0 / (2.0 * 11313.0_f32.powi(2) + 16000.0_f32.powi(2)).sqrt();
    assert!((reader_light(far, [0.0, 0.0, -1.0], 0) - expected).abs() < 0.01);
    assert_eq!(reader_light(far, [0.0, 0.0, -1.0], 40), 255.0);
    // A vertex coincident with a local light takes no local term.
    let on_light = reader_light([-390.0, 230.0, 600.0], [0.0, 0.0, 1.0], 0);
    assert!((on_light - 64.0).abs() < 1.0, "{on_light}");
    // A normal facing a nearby local light brightens it beyond the ambient level.
    let lit = reader_light([-390.0, 230.0, 500.0], [0.0, 0.0, 1.0], 0);
    assert!(lit > 100.0, "{lit}");
}

#[test]
fn installed_reader_exports_and_draws_both_targets_from_the_same_asset() {
    let root = std::env::var_os("REDGUARD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard"));
    let install = match cyrus_assets::install::GameInstall::open(&root) {
        Ok(install) => install,
        Err(error) => return eprintln!("skipped: no install ({error})"),
    };
    let source = cyrus_assets::native::Files::open(&install).unwrap();
    let files = cyrus_assets::game::prepare(&source, "logbook/reader.logbook").unwrap();
    let artwork: LogbookArtwork = serde_json::from_slice(&files["logbook/reader.logbook"]).unwrap();
    artwork.validate().unwrap();
    // Preservation's reader style table: 5 uninitialised; 1 and 2 use gui_low_font; 7 and 9 use the small fonts.
    let styles: Vec<_> = artwork
        .styles
        .iter()
        .map(|style| style.map(|s| (s.font, s.scale, s.alpha)))
        .collect();
    assert_eq!(styles[1..3], [Some((4, 255, 255)); 2]);
    assert!(artwork.styles[1].is_some_and(|s| s.page_palette));
    assert!(artwork.styles[7].is_some_and(|s| !s.page_palette));
    assert_eq!(styles[5], None);
    assert!(
        reader_style(&artwork, Some(b'5')).is_none(),
        "style 5 draws nothing"
    );
    assert!(
        reader_style(&artwork, None).is_some(),
        "a missing prefix draws as style 7"
    );
    assert_eq!(styles[6], Some((2, 255, 180)));
    assert_eq!(styles[7].map(|s| (s.0, s.2)), Some((0, 200)));
    assert_eq!(styles[8].map(|s| (s.0, s.2)), Some((3, 50)));
    assert_eq!(styles[9], Some((1, 255, 255)));
    let mut book =
        cyrus_script::logbook::Logbook::new(&vec!["7,A readable journal entry.".into(); 20])
            .unwrap();
    let bottom = paint_paper(&artwork, &book, [0; 3]);
    book.update(cyrus_script::logbook::LogbookInput {
        home: true,
        ..default()
    });
    let top = paint_paper(&artwork, &book, [0; 3]);
    assert_ne!(top, bottom);
    assert_eq!(top.dimensions(), (640, 480));
    // The scrolls turn with the reader's third angle, and their corners are lit.
    let still = build_scene(&artwork, 0);
    let turned = build_scene(&artwork, 100);
    assert!(!still.faces.is_empty());
    assert_eq!(still.faces.len(), turned.faces.len());
    assert_ne!(still.faces[0].vertices, turned.faces[0].vertices);
    assert!(still.faces.iter().all(|face| {
        face.levels
            .iter()
            .flatten()
            .all(|l| (0.0..=255.0).contains(l))
    }));
}
