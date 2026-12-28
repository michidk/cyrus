//! Tests for `ui`.
use super::*;
#[test]
fn viewport_click_picks_without_enabling_uv_layout() {
    let mut viewer = Viewer::default();
    let ctx = egui::Context::default();
    let pos = egui::pos2(100., 100.);
    for pressed in [None, Some(true), Some(false)] {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400., 300.),
            )),
            ..default()
        };
        input.events.push(egui::Event::PointerMoved(pos));
        if let Some(pressed) = pressed {
            input.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: default(),
            });
        }
        let mut output = ctx.run_ui(input, |ui| {
            camera_input(ui, &ctx, &mut viewer, &Time::default());
        });
        output.textures_delta.clear();
    }
    assert_eq!(viewer.mesh_inspection.pending_pick, Some(Vec2::splat(100.)));
    assert!(!viewer.mesh_inspection.uv);
}

#[test]
fn changing_assets_preserves_mesh_display_settings_and_clears_asset_selection() {
    let entry = serde_json::from_value(serde_json::json!({
        "id": "next", "name": "next.wld", "path": "maps/next.wld",
        "category": "Models", "format": "WLD", "source": "File", "bytes": 0, "error": null
    }))
    .unwrap();
    let mut viewer = Viewer {
        selected_cell: Some(3),
        movie_audio_track: None,
        ..default()
    };
    viewer.terrain_inspection.open = true;
    viewer.mesh_inspection.uv = true;
    viewer.mesh_inspection.vertex_normals = true;
    viewer.mesh_inspection.face_normals = true;
    viewer.mesh_inspection.bounds = true;
    viewer.mesh_inspection.subobjects = true;
    viewer.mesh_inspection.stride = 16;
    viewer.mesh_inspection.normal_length = 0.03;
    viewer.mesh_inspection.pending_pick = Some(Vec2::ONE);
    viewer.shading = Shading::Unlit;
    viewer.edges = true;
    viewer.begin_selection(0, &entry, false);
    assert_eq!(viewer.selected_cell, None);
    assert_eq!(viewer.movie_audio_track, Some(0));
    assert!(!viewer.terrain_inspection.open);
    assert!(viewer.mesh_inspection.uv);
    assert!(viewer.mesh_inspection.vertex_normals);
    assert!(viewer.mesh_inspection.face_normals);
    assert!(viewer.mesh_inspection.bounds);
    assert!(viewer.mesh_inspection.subobjects);
    assert_eq!(viewer.mesh_inspection.stride, 16);
    assert_eq!(viewer.mesh_inspection.normal_length, 0.03);
    assert_eq!(viewer.mesh_inspection.pending_pick, None);
    assert_eq!(viewer.shading, Shading::Unlit);
    assert!(viewer.edges);
}
#[test]
fn large_json_keeps_complete_data_without_laying_out_every_line() {
    let value = serde_json::json!({"values": (0..10000).collect::<Vec<_>>()});
    let mut viewer = Viewer::default();
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.set_max_size(egui::vec2(500., 200.));
        json_view(ui, &mut viewer, &value);
    });
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&viewer.data_text).unwrap(),
        value
    );
    output.textures_delta.clear();
    let text_shapes = output
        .shapes
        .iter()
        .filter(|s| matches!(s.shape, egui::Shape::Text(_)))
        .count();
    assert!(
        text_shapes < 100,
        "laid out {text_shapes} lines for a small viewport"
    );
}
#[test]
fn loading_status_does_not_overlap_the_indicator() {
    for fraction in [None, Some(0.), Some(0.5), Some(1.)] {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_max_width(180.);
            ui.vertical_centered(|ui| {
                loading_bar(ui, fraction, "Preparing selected asset…");
            });
        });
        output.textures_delta.clear();
        let label = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Preparing selected asset…" => {
                    Some(text.pos)
                }
                _ => None,
            })
            .expect("loading stage is visible");
        let indicator = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) => Some(rect.rect),
                egui::Shape::Path(path) => Some(egui::Rect::from_points(&path.points)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(!indicator.is_empty(), "loading indicator is visible");
        for rect in indicator {
            assert!(rect.bottom() < label.y, "status overlaps the indicator");
            assert!(rect.width() <= 180., "indicator exceeds the viewport");
        }
    }
}

#[test]
fn image_collections_show_every_image_without_animation_controls() {
    for (path, format) in [("SYSTEM/POINTERS.BMP", "BMP"), ("SYSTEM/GUI.ANM", "ANM")] {
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "version": cyrus_assets::CATALOG_VERSION, "generation": "test", "palettes": [],
            "entries": [{"id": "pointers", "name": path, "path": path,
                "category": "Images", "format": format, "source": "File", "bytes": 0, "error": null}]
        }))
        .unwrap();
        let pictures = (0..30)
            .map(|index| cyrus_assets::Picture {
                label: format!("Frame {index}"),
                width: 16,
                height: 16,
                rgba: vec![255; 16 * 16 * 4],
                indices: None,
                embedded_palette: false,
            })
            .collect::<Vec<_>>();
        let mut viewer = Viewer {
            selected: Some(0),
            ..default()
        };
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_max_width(320.);
            image_view(ui, &ctx, &mut viewer, Some(&catalog), &pictures, &[]);
        });
        output.textures_delta.clear();
        let labels = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect::<Vec<_>>();
        for label in ["Image 1", "Image 15", "Image 30"] {
            assert!(labels.contains(&label), "missing {label}");
        }
        for label in ["Play", "Loop", "Frame", "Frame time"] {
            assert!(
                !labels.contains(&label),
                "unexpected animation control {label}"
            );
        }
        assert_eq!(viewer.picture_textures.len(), 30);
        for shape in &output.shapes {
            if let egui::Shape::Text(text) = &shape.shape
                && text.galley.text().starts_with("Image ")
            {
                assert!(
                    text.pos.x + text.galley.size().x <= 320.,
                    "image label leaves the grid"
                );
            }
        }
    }
}

#[test]
fn image_palette_defaults_preserve_embedded_artwork() {
    let mut viewer = Viewer {
        palette: ImagePalette::Catalog(0),
        ..default()
    };
    let mut preview = Preview {
        content: Content::Images {
            frames: vec![cyrus_assets::Picture {
                label: "test".into(),
                width: 1,
                height: 1,
                rgba: vec![10, 20, 30, 255],
                indices: Some(vec![1]),
                embedded_palette: true,
            }],
        },
        details: vec![],
        frame_interval_ms: None,
        metadata: None,
        related: vec![],
    };
    preview.frame_interval_ms = Some(125.);
    viewer.set_preview(preview.clone());
    assert_eq!(viewer.frame_ms, 125.);
    assert_eq!(viewer.palette, ImagePalette::Embedded);
    if let Content::Images { frames } = &mut preview.content {
        frames[0].embedded_palette = false;
    }
    viewer.palette = ImagePalette::Catalog(0);
    preview.frame_interval_ms = None;
    viewer.set_preview(preview);
    assert_eq!(viewer.frame_ms, 100.);
    assert_eq!(viewer.palette, ImagePalette::Indices);
}
#[test]
fn standalone_terrain_opens_its_heightmap() {
    let mut viewer = Viewer::default();
    viewer.set_preview(Preview {
        content: Content::Model {
            frames: vec!["terrain.glb".into()],
            palettes: vec![],
            data: Some(serde_json::json!({"combined":{"width":256,"height":256}})),
        },
        metadata: None,
        frame_interval_ms: None,
        details: vec![],
        related: vec![],
    });
    assert!(viewer.terrain_inspection.open);
}

#[test]
fn indexed_image_selects_only_a_referenced_palette() {
    let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "version": cyrus_assets::CATALOG_VERSION, "generation": "test",
            "palettes": [{"name":"unused.col", "colors":[]}, {"name":"used.col", "colors":[]}],
            "entries": [
                {"id":"unused", "name":"unused.col", "path":"unused.col", "category":"Palettes", "format":"COL", "source":"File", "bytes":0, "error":null},
                {"id":"used", "name":"used.col", "path":"used.col", "category":"Palettes", "format":"COL", "source":"File", "bytes":0, "error":null}
            ]
        })).unwrap();
    let mut viewer = Viewer {
        catalog: Some(catalog),
        ..default()
    };
    viewer.set_preview(Preview {
        content: Content::Images {
            frames: vec![cyrus_assets::Picture {
                label: "image".into(),
                width: 1,
                height: 1,
                rgba: vec![0, 0, 0, 255],
                indices: Some(vec![0]),
                embedded_palette: false,
            }],
        },
        metadata: None,
        frame_interval_ms: None,
        details: vec![],
        related: vec!["used".into()],
    });
    assert_eq!(viewer.palette, ImagePalette::Catalog(1));
    let preview = viewer.preview.take().unwrap();
    let catalog = viewer.catalog.take().unwrap();
    viewer.palette = ImagePalette::Indices;
    let Content::Images { frames } = &preview.content else {
        unreachable!()
    };
    let ctx = egui::Context::default();
    let mut labels = Vec::new();
    let mut pointer = egui::Pos2::ZERO;
    for frame in 0..4 {
        let mut input = egui::RawInput::default();
        if frame == 1 || frame == 2 {
            input.events = vec![
                egui::Event::PointerMoved(pointer),
                egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed: frame == 1,
                    modifiers: egui::Modifiers::default(),
                },
            ];
        }
        let mut output = ctx.run_ui(input, |ui| {
            image_view(
                ui,
                &ctx,
                &mut viewer,
                Some(&catalog),
                frames,
                &preview.related,
            );
        });
        output.textures_delta.clear();
        if frame == 0 {
            pointer = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Without palette" => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("palette dropdown");
        }
        labels = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_string()),
                _ => None,
            })
            .collect();
    }
    assert!(labels.iter().any(|label| label == "used.col"), "{labels:?}");
    assert!(!labels.iter().any(|label| label == "unused.col"));
}

#[test]
fn movie_tracks_render_while_preview_is_taken_for_drawing() {
    let ctx = egui::Context::default();
    let mut viewer = Viewer::default();
    let tracks = [cyrus_assets::MovieAudioTrack {
        index: 1,
        wav: "audio.wav".into(),
        sample_rate: 22050,
        channels: 1,
        bits_per_sample: 8,
        sample_frames: 22050,
    }];
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        movie_view(ui, &ctx, &mut viewer, 1., &tracks);
    });
    output.textures_delta.clear();
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.text().starts_with("Track 2"))));
}

#[test]
fn spatial_preview_opens_on_a_populated_layer() {
    let mut viewer = Viewer::default();
    viewer.set_preview(Preview {
        content: Content::Spatial {
            scene: None,
            cells: vec![
                cyrus_assets::SpatialCell {
                    center: [0.; 3],
                    half_extent: 8.,
                    depth: 0,
                    visible_indices: 0,
                    visibility_ids: Vec::new(),
                },
                cyrus_assets::SpatialCell {
                    center: [1., 5., 1.],
                    half_extent: 1.,
                    depth: 3,
                    visible_indices: 4,
                    visibility_ids: Vec::new(),
                },
            ],
            value: serde_json::Value::Null,
        },
        details: vec![],
        frame_interval_ms: None,
        metadata: None,
        related: vec![],
    });
    assert_eq!(viewer.spatial_depth, 3);
    assert_eq!(viewer.slice_y, 5.);
}
#[test]
fn archive_members_are_visible_independently_of_format_labels() {
    let member = cyrus_assets::Entry {
        id: String::new(),
        name: "member".into(),
        path: "fxart/DRINT.ROB".into(),
        category: Category::Models,
        format: "Model".into(),
        source: cyrus_assets::Source::Model(0),
        bytes: 0,
        error: None,
    };
    assert!(in_listing(&member, "ROB", Some("fxart/DRINT.ROB")));
    assert!(!in_listing(&member, "ROB", Some("fxart/OTHER.ROB")));
    assert!(!in_listing(&member, "Model", None));
    let other = cyrus_assets::Entry {
        category: Category::Other,
        source: cyrus_assets::Source::File,
        ..member
    };
    let mut viewer = Viewer::default();
    viewer.set_catalog(Catalog {
        version: cyrus_assets::CATALOG_VERSION,
        generation: String::new(),
        entries: vec![other],
        palettes: vec![],
    });
    assert_eq!(viewer.catalog.as_ref().unwrap().entries.len(), 1);
    assert_eq!(viewer.format, "Other");
}
#[test]
fn browsing_separates_extensions_and_groups_numbered_texture_banks() {
    let mut entry = cyrus_assets::Entry {
        id: String::new(),
        name: String::new(),
        path: "maps/ISLAND.RGM".into(),
        category: Category::Worlds,
        format: "RGM".into(),
        source: cyrus_assets::Source::File,
        bytes: 0,
        error: None,
    };
    assert_eq!(entry.format_label(), "RGM");
    entry.path = "maps/ISLAND.WLD".into();
    entry.format = "WLD".into();
    assert_eq!(entry.format_label(), "WLD");
    entry.path = "fxart/TEXBSI.168".into();
    entry.format = "168".into();
    assert_eq!(entry.format_label(), "TEXBSI");
    entry.source = cyrus_assets::Source::Image(0);
    assert_eq!(entry.format_label(), "TEXBSI");
    assert!(entry.is_member());
    entry.source = cyrus_assets::Source::World(1);
    assert_eq!(entry.format_label(), "World previews");
    assert!(!entry.is_member());
}
