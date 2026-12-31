#![cfg_attr(windows, windows_subsystem = "windows")]
#![deny(clippy::unwrap_used)]

//! The launcher window: the original Redguard launcher, recreated, with its artwork read from the
//! player's own `REDGUARD.EXE`. Game Options holds the game files, the mods and the faithful or
//! modern presentation. Without the artwork it shows plain buttons instead.
mod picker;
mod support;
mod theme;

use cyrus_launcher::artwork::{Artwork, BUTTON_POSITIONS, Button, Image};
use cyrus_launcher::cheats::{self, Cheat};
use cyrus_launcher::fidelity::{self, Area, Choices, Mode};
use cyrus_launcher::install;
use cyrus_launcher::launch::{self, Options};
use cyrus_launcher::lettering;
use cyrus_launcher::mods::{self, Installed};
use cyrus_launcher::settings::Change;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, TextureHandle, TextureOptions, Vec2};
use std::collections::BTreeSet;
use std::path::PathBuf;
use theme::{ERROR, GOLD, GOLD_DIM, PARCHMENT, RED};

const WIDTH: f32 = 640.0;
const HEIGHT: f32 = 480.0;
const PROJECT: &str = "https://github.com/michidk/cyrus";
const ISSUES: &str = "https://github.com/michidk/cyrus/issues";
/// What a button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Play,
    Options,
    Mods,
    Support,
    Quit,
}

/// Where a button's artwork comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Art {
    /// The original launcher's bitmaps for this button, by their index in the artwork.
    Original(usize),
    /// Assembled from the letters of the original bitmaps: "Mods".
    Mods,
}

/// A button, the slot of the original 640 by 480 layout it sits in (the original has six, the
/// fourth for a web link that this launcher does not show), and its fallback label.
struct Entry {
    action: Action,
    label: &'static str,
    art: Art,
    slot: usize,
}

const ENTRIES: [Entry; 5] = [
    Entry {
        action: Action::Play,
        label: "Play Redguard",
        art: Art::Original(0),
        slot: 0,
    },
    Entry {
        action: Action::Options,
        label: "Game Options",
        art: Art::Original(1),
        slot: 1,
    },
    Entry {
        action: Action::Mods,
        label: "Mods",
        art: Art::Mods,
        slot: 2,
    },
    Entry {
        action: Action::Support,
        label: "Technical Support",
        art: Art::Original(2),
        slot: 3,
    },
    Entry {
        action: Action::Quit,
        label: "Quit",
        art: Art::Original(5),
        slot: 5,
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Game,
    Graphics,
    Cheats,
}

#[derive(PartialEq)]
enum Dialog {
    None,
    Options(Page),
    Mods,
    Error(String),
    Support,
}

/// A button's three bitmaps and where the original layout puts its top-left corner.
struct Placed {
    action: Action,
    button: Button,
    origin: (u32, u32),
}

struct Textures {
    background: TextureHandle,
    /// Up, focus, down for each button, and the rectangle it fills.
    buttons: Vec<([TextureHandle; 3], Rect, Action)>,
}

enum Export {
    Idle,
    Writing(std::sync::mpsc::Receiver<anyhow::Result<PathBuf>>),
    Saved(PathBuf),
    Failed(String),
}

struct App {
    launcher: PathBuf,
    game: Option<support::Game>,
    generation: Option<support::Game>,
    generation_status: Option<String>,
    diagnostics: support::Diagnostics,
    saves: Vec<support::Save>,
    selected_save: Option<support::Save>,
    export: Export,
    options: Options,
    remembered: Option<PathBuf>,
    /// The game folder found without asking (`REDGUARD_DIR` or the usual places).
    found: Option<PathBuf>,
    /// Shown instead of the launcher until a game folder is known.
    picker: Option<picker::Picker>,
    installed: Installed,
    active: BTreeSet<String>,
    choices: Choices,
    cheats: cheats::State,
    art: Option<Artwork>,
    placed: Vec<Placed>,
    textures: Option<Textures>,
    dialog: Dialog,
    /// The button under the mouse.
    focus: Option<usize>,
    /// The last problem saving a choice, shown in the options dialog.
    problem: Option<String>,
}

fn texture(context: &egui::Context, name: &str, image: &Image) -> TextureHandle {
    let pixels = egui::ColorImage::from_rgba_unmultiplied(
        [image.width as usize, image.height as usize],
        &image.rgba,
    );
    context.load_texture(name, pixels, TextureOptions::NEAREST)
}

/// `entry`'s artwork, right-aligned in its slot of the original layout and centred on it. `None` when
/// a label has to be cut from original bitmaps that do not separate into letters.
fn place(entry: &Entry, art: &Artwork) -> Option<Placed> {
    let slot = art.buttons.get(entry.slot)?;
    let (slot_x, slot_y) = BUTTON_POSITIONS[entry.slot];
    let button = match entry.art {
        Art::Original(index) => art.buttons.get(index)?.clone(),
        Art::Mods => lettering::label(art, &lettering::MODS)?,
    };
    let button = Button {
        up: lettering::cut_out(&button.up),
        focus: lettering::cut_out(&button.focus),
        down: lettering::cut_out(&button.down),
    };
    let x = (slot_x + slot.up.width).saturating_sub(button.up.width);
    let y = (slot_y + slot.up.height / 2).saturating_sub(button.up.height / 2);
    Some(Placed {
        action: entry.action,
        button,
        origin: (x, y),
    })
}

/// Open a web page or folder with the system's default program.
fn open(target: &std::ffi::OsStr) -> std::io::Result<()> {
    let mut command = if cfg!(windows) {
        std::process::Command::new("explorer")
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    command.arg(target).spawn().map(drop)
}

impl App {
    fn new() -> Self {
        let mut app = Self {
            game: None,
            diagnostics: support::Diagnostics::default(),
            saves: Vec::new(),
            selected_save: None,
            export: Export::Idle,
            launcher: std::env::current_exe().unwrap_or_default(),
            options: Options::default(),
            generation: None,
            generation_status: None,
            remembered: launch::remembered_install(),
            found: None,
            picker: None,
            installed: Installed::default(),
            active: BTreeSet::new(),
            choices: Choices::default(),
            cheats: cheats::State::default(),
            art: None,
            placed: Vec::new(),
            textures: None,
            dialog: Dialog::None,
            focus: Some(0),
            problem: None,
        };
        let mut problems = Vec::new();
        match Options::load(&launch::options_file()) {
            Ok(options) => app.options = options,
            Err(error) => problems.push(format!("{error:#}")),
        }
        app.find_install();
        match mods::scan(&mods::mods_dir()) {
            Ok(installed) => app.installed = installed,
            Err(error) => problems.push(format!("{error:#}")),
        }
        match mods::load_active(&mods::active_file()) {
            Ok(active) => app.active = active,
            Err(error) => problems.push(format!("{error:#}")),
        }
        match fidelity::load(&fidelity::settings_file()) {
            Ok(choices) => app.choices = choices,
            Err(error) => problems.push(format!("{error:#}")),
        }
        match cheats::load(app.game_folder().map(PathBuf::as_path)) {
            Ok(state) => app.cheats = state,
            Err(error) => problems.push(format!("{error:#}")),
        }
        if !problems.is_empty() {
            app.dialog = Dialog::Error(problems.join("\n"));
        }
        app.load_artwork();
        app
    }

    /// Keeps the game folder that was chosen before if it still holds the game, else searches, else
    /// asks. A folder that has gone away is dropped from this run only; nothing is rewritten.
    fn find_install(&mut self) {
        let known = self.options.install.clone().or(self.remembered.clone());
        if let Some(root) = known
            .as_deref()
            .and_then(|path| install::resolve(path).ok())
        {
            // Shown and passed on as resolved, so a path saved as `\\?\D:\...` reads `D:\...`.
            match self.options.install {
                Some(_) => self.options.install = Some(root),
                None => self.remembered = Some(root),
            }
            return;
        }
        self.options.install = None;
        self.remembered = None;
        let program = self.launcher.parent();
        self.found = install::locate(&install::Machine::current(), program);
        if self.found.is_none() {
            self.picker = Some(picker::Picker::new(known.as_deref()));
        }
    }

    /// The player chose `root`: use it for this launcher and remember it for the game.
    fn install_chosen(&mut self, root: PathBuf) {
        self.found = Some(root.clone());
        self.select_install(Some(root.clone()));
        if let Err(error) = install::remember(&root) {
            self.problem = Some(format!("{error:#}"));
        }
        self.picker = None;
        if let Some(problem) = self.problem.clone() {
            self.dialog = Dialog::Error(problem);
        }
    }

    /// The game folder the artwork is read from: the one picked here, else the one the game remembered.
    fn game_folder(&self) -> Option<&PathBuf> {
        self.options
            .install
            .as_ref()
            .or(self.remembered.as_ref())
            .or(self.found.as_ref())
    }

    fn load_artwork(&mut self) {
        self.textures = None;
        self.placed.clear();
        self.art = self.game_folder().and_then(|game| Artwork::load(game));
        let Some(art) = &self.art else {
            return;
        };
        let placed: Option<Vec<Placed>> = ENTRIES.iter().map(|entry| place(entry, art)).collect();
        match placed {
            Some(placed) => self.placed = placed,
            // When the new labels cannot be cut from the original bitmaps, plain buttons show instead
            // of a half-lettered screen.
            None => self.art = None,
        }
    }

    /// Reports the result of persisting the group the player changed.
    fn record_save(&mut self, result: anyhow::Result<()>) {
        self.problem = result.err().map(|error| format!("{error:#}"));
    }

    fn play(&mut self, context: &egui::Context) {
        if self.generation.is_some() {
            self.dialog = Dialog::Error(
                "Wait for asset generation to finish, or cancel it before starting the game."
                    .into(),
            );
            return;
        }
        if self.game.is_some() {
            return;
        }
        if let Some(problem) = self.problem.clone() {
            self.dialog = Dialog::Error(problem);
            return;
        }
        let started = launch::find_game(&self.launcher).and_then(|game| {
            support::Game::spawn(std::process::Command::new(&game).args(self.options.arguments()))
                .map_err(|error| anyhow::anyhow!("{}: {error}", game.display()))
        });
        match started {
            Ok(game) => {
                self.game = Some(game);
                context.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                context.request_repaint();
            }
            Err(error) => {
                self.diagnostics = support::Diagnostics::default();
                self.diagnostics.failure =
                    Some(format!("Redguard could not be started ({error:#})."));
                self.show_support();
            }
        }
    }

    fn show_support(&mut self) {
        self.dialog = Dialog::Support;
        self.selected_save = None;
        self.export = Export::Idle;
        self.saves =
            support::saves(&cyrus_config::config_dir().join("slots")).unwrap_or_else(|e| {
                self.export = Export::Failed(format!(
                    "Could not list saves ({e}). You can still export diagnostics."
                ));
                Vec::new()
            });
    }

    fn report_settings(&self) -> String {
        let mut lines = Vec::new();
        for area in Area::ALL {
            lines.push(format!("{} = {:?}", area.key(), self.choices.mode(area)));
        }
        for id in &self.active {
            let version = self
                .installed
                .mods
                .iter()
                .find(|m| &m.id == id)
                .and_then(|m| m.version.as_deref())
                .unwrap_or("version unavailable");
            lines.push(format!("Mod {id} ({version})"));
        }
        lines.join("\n")
    }

    fn export_bundle(&mut self) {
        let folder = cyrus_config::config_dir().join("support");
        let diagnostics = self.diagnostics.clone();
        let settings = self.report_settings();
        let save = self.selected_save.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.export = Export::Writing(receiver);
        std::thread::spawn(move || {
            let logs = std::env::var_os("CYRUS_LOG_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| cyrus_config::log_dir().to_owned());
            let _ = sender.send(diagnostics.export(&folder, &logs, &settings, save.as_ref()));
        });
    }

    fn support_dialog(&mut self, context: &egui::Context) {
        theme::dialog(context, "Technical Support", |ui| {
            if let Some(message) = &self.diagnostics.failure {
                ui.label(egui::RichText::new(message).color(ERROR));
            }
            ui.label("Export a local ZIP with platform details, current launcher settings, enabled mods and recent game output. Nothing is uploaded.");
            if let Export::Writing(receiver) = &self.export {
                self.export = match receiver.try_recv() {
                    Ok(Ok(path)) => Export::Saved(path),
                    Ok(Err(error)) => Export::Failed(format!("Export failed ({error:#})")),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        Export::Failed("Export stopped unexpectedly.".into())
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        ui.spinner();
                        ui.label("Writing support bundle…");
                        context.request_repaint_after(std::time::Duration::from_millis(100));
                        return;
                    }
                };
            }
            ui.add_space(6.0);
            egui::ComboBox::from_label("Saved game")
                .selected_text(
                    self.selected_save
                        .as_ref()
                        .map_or("Do not include", |s| s.name.as_str()),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.selected_save, None, "Do not include");
                    for (i, save) in self.saves.iter().enumerate() {
                        let label = if i == 0 {
                            format!("{} (most recent)", save.name)
                        } else {
                            save.name.clone()
                        };
                        ui.selectable_value(&mut self.selected_save, Some(save.clone()), label);
                    }
                });
            ui.label(theme::muted("Logs can contain personal paths. A save includes progress and may contain a thumbnail. Review the ZIP before sharing and keep saves private."));
            match &self.export {
                Export::Saved(path) => {
                    ui.label("Bundle saved in the Cyrus support folder");
                    theme::path(ui, &path.display().to_string());
                    if let Some(folder) = path.parent()
                        && ui.link("Open folder").clicked()
                    {
                        let _ = open(folder.as_os_str());
                    }
                }
                Export::Failed(error) => {
                    ui.label(egui::RichText::new(error).color(ERROR));
                }
                _ => {}
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, "Export ZIP").clicked() {
                    self.export_bundle();
                    context.request_repaint();
                }
                if theme::secondary(ui, "Issue tracker").clicked() {
                    let _ = open(ISSUES.as_ref());
                }
                if theme::secondary(ui, "Done").clicked() {
                    self.dialog = Dialog::None;
                }
            });
        });
    }

    fn activate(&mut self, action: Action, context: &egui::Context) {
        match action {
            Action::Play => self.play(context),
            Action::Options => self.dialog = Dialog::Options(Page::Game),
            Action::Mods => self.dialog = Dialog::Mods,
            Action::Support => self.show_support(),
            Action::Quit => context.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    fn screen(&mut self, ui: &mut egui::Ui) {
        let context = ui.ctx().clone();
        if self.textures.is_none()
            && let Some(art) = &self.art
        {
            self.textures = Some(Textures {
                background: texture(&context, "background", &art.background),
                buttons: self
                    .placed
                    .iter()
                    .enumerate()
                    .map(|(i, placed)| {
                        let states = [
                            texture(&context, &format!("b{i}u"), &placed.button.up),
                            texture(&context, &format!("b{i}f"), &placed.button.focus),
                            texture(&context, &format!("b{i}d"), &placed.button.down),
                        ];
                        let (x, y) = placed.origin;
                        let rect = Rect::from_min_size(
                            Pos2::new(x as f32, y as f32),
                            states[0].size_vec2(),
                        );
                        (states, rect, placed.action)
                    })
                    .collect(),
            });
        }
        let modal = self.dialog != Dialog::None;
        let mut clicked = None;
        let mut hovered = None;
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        if let Some(textures) = &self.textures {
            let full = Rect::from_min_size(Pos2::ZERO, Vec2::new(WIDTH, HEIGHT));
            ui.painter()
                .image(textures.background.id(), full, uv, Color32::WHITE);
            for (i, (states, rect, _)) in textures.buttons.iter().enumerate() {
                let rect = *rect;
                let sense = if modal {
                    Sense::hover()
                } else {
                    Sense::click()
                };
                let response = ui.interact(rect, ui.id().with(i), sense);
                if !modal && response.hovered() {
                    hovered = Some(i);
                }
                if response.clicked() {
                    clicked = Some(i);
                }
                let state = if !modal && response.is_pointer_button_down_on() {
                    2
                } else if !modal && self.focus == Some(i) {
                    1
                } else {
                    0
                };
                ui.painter()
                    .image(states[state].id(), rect, uv, Color32::WHITE);
            }
        } else {
            ui.add_space(120.0);
            ui.vertical_centered(|ui| {
                ui.heading(egui::RichText::new("Redguard").size(40.0).color(RED));
                ui.label("The original launcher artwork is shown when REDGUARD.EXE is in your game folder.");
                ui.add_space(20.0);
                for (i, entry) in ENTRIES.iter().enumerate() {
                    let button = ui.add_enabled(
                        !modal,
                        egui::Button::new(entry.label).min_size(Vec2::new(220.0, 30.0)),
                    );
                    if button.hovered() {
                        hovered = Some(i);
                    }
                    if button.clicked() {
                        clicked = Some(i);
                    }
                }
            });
        }
        self.corner_mark(ui, modal);
        if modal {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, Color32::from_black_alpha(150));
        }
        if hovered.is_some() {
            self.focus = hovered;
        }
        if let Some(i) = clicked {
            self.activate(ENTRIES[i].action, &context);
        }
    }

    /// cyrus's own mark in the corner the original art leaves to the map.
    fn corner_mark(&self, ui: &mut egui::Ui, modal: bool) {
        let text = format!(
            "cyrus {} · github.com/michidk/cyrus",
            env!("CARGO_PKG_VERSION")
        );
        let galley = ui
            .painter()
            .layout_no_wrap(text, egui::FontId::proportional(12.0), PARCHMENT);
        let rect = Rect::from_min_size(
            Pos2::new(10.0, HEIGHT - 28.0),
            galley.size() + Vec2::new(14.0, 8.0),
        );
        let sense = if modal {
            Sense::hover()
        } else {
            Sense::click()
        };
        let link = ui.interact(rect, ui.id().with("project"), sense);
        let hover = !modal && link.hovered();
        ui.painter().rect(
            rect,
            4.0,
            Color32::from_black_alpha(if hover { 200 } else { 150 }),
            egui::Stroke::new(1.0, if hover { GOLD } else { GOLD_DIM }),
            egui::StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.min + Vec2::new(7.0, 4.0), galley, PARCHMENT);
        if hover {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if link.clicked() {
            let _ = open(PROJECT.as_ref());
        }
    }

    fn dialogs(&mut self, context: &egui::Context) {
        match &self.dialog {
            Dialog::None => {}
            Dialog::Support => self.support_dialog(context),
            Dialog::Error(text) => {
                let text = text.clone();
                let mut close = false;
                theme::dialog(context, "Problem", |ui| {
                    ui.label(egui::RichText::new(&text).color(ERROR));
                    theme::footer(ui, |ui| close = theme::primary(ui, "OK").clicked());
                });
                if close {
                    self.dialog = Dialog::None;
                }
            }
            Dialog::Mods => {
                let mut done = false;
                theme::dialog(context, "Mods", |ui| {
                    self.mods_page(ui);
                    if let Some(problem) = &self.problem {
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(problem).color(ERROR));
                    }
                    theme::footer(ui, |ui| done = theme::primary(ui, "Done").clicked());
                });
                if done {
                    self.dialog = Dialog::None;
                }
            }
            Dialog::Options(page) => {
                let mut page = *page;
                let mut done = false;
                theme::dialog(context, "Game Options", |ui| {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut page, Page::Game, "Game");
                        ui.selectable_value(&mut page, Page::Graphics, "Graphics and sound");
                        ui.selectable_value(&mut page, Page::Cheats, "Cheats");
                    });
                    ui.add_space(4.0);
                    match page {
                        Page::Game => {
                            theme::list(ui).show(ui, |ui| self.game_page(ui));
                        }
                        Page::Graphics => self.graphics_page(ui),
                        Page::Cheats => self.cheats_page(ui),
                    }
                    if let Some(problem) = &self.problem {
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(problem).color(ERROR));
                    }
                    theme::footer(ui, |ui| done = theme::primary(ui, "Done").clicked());
                });
                self.dialog = if done {
                    Dialog::None
                } else {
                    Dialog::Options(page)
                };
            }
        }
    }

    fn select_install(&mut self, install: Option<PathBuf>) {
        match self
            .options
            .select_install(install, self.remembered.as_deref())
        {
            Ok(state) => {
                self.cheats = state;
                self.record_save(
                    Change::GameOptions(&self.options).save(cyrus_config::config_dir()),
                );
                self.load_artwork();
            }
            Err(error) => self.problem = Some(format!("{error:#}")),
        }
    }

    fn game_page(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, "Game files");
        match self.game_folder() {
            Some(game) => theme::path(ui, &game.display().to_string()),
            None => theme::path(
                ui,
                "Not chosen yet. The game searches for it when it starts.",
            ),
        }
        ui.horizontal(|ui| {
            if theme::secondary(ui, "Choose folder…").clicked()
                && let Some(folder) = rfd::FileDialog::new().pick_folder()
            {
                self.select_install(Some(folder));
            }
            if self.options.install.is_some()
                && theme::secondary(ui, "Search automatically").clicked()
            {
                self.select_install(None);
            }
        });
        theme::section(ui, "Start");
        let mut changed = false;
        theme::row(
            ui,
            "Skip the splash screen",
            "Open the menu without the opening logos.",
            |ui| changed = theme::toggle(ui, &mut self.options.skip_splash).changed(),
        );
        theme::row(
            ui,
            "Skip movies",
            "Play no movies except those opened from the Movies menu.",
            |ui| changed |= theme::toggle(ui, &mut self.options.skip_movies).changed(),
        );
        if changed {
            self.record_save(Change::GameOptions(&self.options).save(cyrus_config::config_dir()));
        }
        theme::section(ui, "Optional model pack");
        ui.label(theme::muted("Generate once here, then select Original or Reworked in the in-game menu. Independent of graphics fidelity."));
        ui.label(theme::muted("Redguard-only barrel remodels: individual staves, hoops, rivets and a new procedural wood/iron material. Other models remain Original. No Skyrim/Oblivion, scans or downloads."));
        if self.generation.is_some() {
            ui.spinner();
            ui.label("Generating local assets… You can keep using the launcher.");
            if theme::secondary(ui, "Cancel generation").clicked()
                && let Some(mut generation) = self.generation.take()
            {
                match generation.stop() {
                    Ok(()) => {
                        self.generation_status = Some(
                            "Generation cancelled; the previous completed pack is preserved."
                                .into(),
                        )
                    }
                    Err(error) => self.problem = Some(format!("Cancel generation: {error}")),
                }
            }
        } else if ui
            .add_enabled(
                self.game_folder().is_some() && self.game.is_none(),
                egui::Button::new("Generate reworked assets"),
            )
            .clicked()
        {
            let result = launch::find_game(&self.launcher).and_then(|game| {
                let mut command = std::process::Command::new(game);
                command.arg("--generate-reworked-models");
                if let Some(install) = self.game_folder() {
                    command.arg("--install").arg(install);
                }
                support::Game::spawn(&mut command).map_err(Into::into)
            });
            match result {
                Ok(generation) => {
                    self.generation = Some(generation);
                    self.generation_status = None;
                }
                Err(error) => self.problem = Some(format!("Start asset generation: {error:#}")),
            }
        }
        if let Some(status) = &self.generation_status {
            ui.label(theme::muted(status));
        }
    }

    fn mods_page(&mut self, ui: &mut egui::Ui) {
        let unavailable = self.installed.unavailable_active(&self.active);
        if self.installed.mods.is_empty()
            && self.installed.problems.is_empty()
            && unavailable.is_empty()
        {
            theme::section(ui, "No mods installed");
            ui.label(theme::muted(&format!(
                "Mods go in {}.",
                mods::mods_dir().display()
            )));
            return;
        }
        theme::section(ui, "Mods");
        ui.label(theme::muted("Active mods load when the game starts."));
        let mut changed = false;
        theme::list(ui).show(ui, |ui| {
            for entry in &self.installed.mods {
                let version = entry.version.as_ref().map(|version| format!("v{version}"));
                let byline = entry
                    .author
                    .as_ref()
                    .map(|author| format!("By {author}. "))
                    .unwrap_or_default();
                let mut on = self.active.contains(&entry.id);
                theme::titled_row(
                    ui,
                    &entry.name,
                    version.as_deref(),
                    &format!("{byline}{}", entry.description),
                    |ui| {
                        if theme::toggle(ui, &mut on).changed() {
                            changed = true;
                        }
                    },
                );
                if on {
                    self.active.insert(entry.id.clone());
                } else {
                    self.active.remove(&entry.id);
                }
            }
            for (folder, reason) in &self.installed.problems {
                ui.label(egui::RichText::new(format!("{folder}: {reason}")).color(ERROR));
            }
            if !unavailable.is_empty() {
                theme::section(ui, "Unavailable active mods");
            }
            for id in &unavailable {
                theme::row(
                    ui,
                    id,
                    "This active mod has no readable manifest. Disable it or restore its files.",
                    |ui| {
                        if theme::secondary(ui, "Disable").clicked() {
                            self.active.remove(id);
                            changed = true;
                        }
                    },
                );
            }
        });
        if changed {
            self.record_save(Change::Mods(&self.active).save(cyrus_config::config_dir()));
        }
    }

    fn cheats_page(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, "Cheats");
        ui.label(theme::muted(
            "They change how the game plays and are kept in REDGUARD.CHT in the game folder, which the original game shares. Without that file every cheat is off.",
        ));
        let mut changed = false;
        for cheat in Cheat::ALL {
            let mut on = self.cheats.is_on(cheat);
            theme::row(ui, cheat.label(), cheat.detail(), |ui| {
                if theme::toggle(ui, &mut on).changed() {
                    self.cheats.set(cheat, on);
                    changed = true;
                }
            });
        }
        ui.add_space(6.0);
        if ui
            .add_enabled(self.cheats.any_on(), egui::Button::new("Turn all off"))
            .clicked()
        {
            self.cheats.clear();
            changed = true;
        }
        if changed {
            self.problem = match self.game_folder() {
                Some(folder) => cheats::save(folder, &self.cheats)
                    .err()
                    .map(|error| format!("{error:#}")),
                None => Some("Choose your game files before changing cheats.".into()),
            };
        }
    }

    fn graphics_page(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        theme::section(ui, "Presentation");
        ui.label(theme::muted(
            "Faithful matches the original. Modern changes only how it looks and sounds.",
        ));
        ui.horizontal(|ui| {
            let uniform = self.choices.uniform();
            if ui
                .selectable_label(uniform == Some(Mode::Faithful), "All faithful")
                .clicked()
            {
                self.choices = Choices::all(Mode::Faithful);
                changed = true;
            }
            if ui
                .selectable_label(uniform == Some(Mode::Modern), "All modern")
                .clicked()
            {
                self.choices = Choices::all(Mode::Modern);
                changed = true;
            }
            if uniform.is_none() {
                ui.label(theme::muted("Custom"));
            }
        });
        theme::list(ui).show(ui, |ui| {
            for area in Area::ALL {
                let mut modern = self.choices.mode(area) == Mode::Modern;
                theme::row(ui, area.label(), area.modern_effect(), |ui| {
                    if theme::toggle(ui, &mut modern).changed() {
                        self.choices
                            .set(area, if modern { Mode::Modern } else { Mode::Faithful });
                        changed = true;
                    }
                });
            }
        });
        if changed {
            self.record_save(Change::Presentation(&self.choices).save(cyrus_config::config_dir()));
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(generation) = &mut self.generation {
            let _ = generation.stop();
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(generation) = &mut self.generation {
            context.request_repaint_after(std::time::Duration::from_millis(250));
            match generation.poll() {
                Ok(None) => {}
                Ok(Some(support::Exit::Clean)) => {
                    self.generation = None;
                    self.generation_status = Some("Generation complete. Select Reworked under Asset pack in the in-game menu.".into());
                }
                Ok(Some(support::Exit::Failed(report))) => {
                    self.generation = None;
                    self.generation_status =
                        Some(format!("Generation failed: {}", report.summary()));
                }
                Err(error) => {
                    self.generation_status = Some(format!("Generation process: {error}"));
                }
            }
        }
        let Some(game) = &mut self.game else { return };
        match game.poll() {
            Ok(None) => {
                context.request_repaint_after(std::time::Duration::from_millis(500));
                return;
            }
            Ok(Some(support::Exit::Clean)) => {
                context.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            Ok(Some(support::Exit::Failed(report))) => {
                self.diagnostics = report;
                self.show_support();
            }
            Err(error) => {
                self.dialog = Dialog::Error(format!("Lost contact with the game ({error})."))
            }
        }
        self.game = None;
        context.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        context.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let context = ui.ctx().clone();
        if self.game.is_some() {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.centered_and_justified(|ui| ui.heading("Redguard is running"));
            });
            return;
        }
        let backdrop = egui::Frame::NONE.fill(Color32::from_rgb(40, 28, 18));
        if let Some(mut picker) = self.picker.take() {
            let outcome = egui::CentralPanel::default()
                .frame(backdrop)
                .show(ui, |ui| picker.show(ui))
                .inner;
            match outcome {
                picker::Outcome::Waiting => self.picker = Some(picker),
                picker::Outcome::Chosen(root) => self.install_chosen(root),
                picker::Outcome::Quit => context.send_viewport_cmd(egui::ViewportCommand::Close),
            }
            return;
        }
        egui::CentralPanel::default()
            .frame(backdrop)
            .show(ui, |ui| self.screen(ui));
        self.dialogs(&context);
        // Enter starts the game and Escape backs out, as in the original.
        if self.dialog == Dialog::None {
            if context.input(|input| input.key_pressed(egui::Key::Enter)) {
                self.play(&context);
            }
        } else if !matches!(self.export, Export::Writing(_))
            && context.input(|input| input.key_pressed(egui::Key::Escape))
        {
            self.dialog = Dialog::None;
        }
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(concat!("Cyrus Launcher v", env!("CARGO_PKG_VERSION")))
            .with_inner_size([WIDTH, HEIGHT])
            .with_resizable(false)
            .with_maximize_button(false),
        ..Default::default()
    };
    eframe::run_native(
        "cyrus launcher",
        options,
        Box::new(|cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(App::new()))
        }),
    )
}
