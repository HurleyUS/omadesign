use super::*;
use eframe::egui::{Event, Key, Modifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shortcut {
    Save,
    SaveAs,
    Open,
    Place,
    New,
    Export,
    Undo,
    Redo,
    Copy,
    Cut,
    Paste,
    CopyStyle,
    PasteStyle,
    CopyAdjustments,
    PasteAdjustments,
    Duplicate,
    SelectAll,
    Group,
    Ungroup,
    Combine,
    Release,
    Forward,
    Front,
    Backward,
    Back,
    Fit,
    ActualSize,
    ZoomIn,
    ZoomOut,
    Help,
    ToggleGuides,
    ToggleSnapping,
    FreeTransform,
    ToggleKeyHud,
    FlipHorizontal,
    FlipVertical,
    CreateArtwork,
    FocusCanvas,
    NextDocument,
    PreviousDocument,
    CloseDocument,
    ToolPoints,
    NewPixelLayer,
    ToggleQuickMask,
    MergeActive,
    MergeVisible,
    StampActive,
    StampVisible,
    ToggleLayerClipping,
}

impl Shortcut {
    pub(super) fn available(self, persona: Persona) -> bool {
        if matches!(self,Self::MergeActive|Self::MergeVisible|Self::StampActive|Self::StampVisible|Self::ToggleLayerClipping) {return persona==Persona::Pixel;}
        if self == Self::ToggleQuickMask {return persona == Persona::Pixel;}
        if self == Self::ToolPoints { return true; }
        if self == Self::NewPixelLayer { return persona == Persona::Pixel; }
        if self == Self::CreateArtwork {
            return matches!(persona, Persona::Design | Persona::Layout | Persona::Motion);
        }
        if matches!(self, Self::FlipHorizontal | Self::FlipVertical) {
            return matches!(persona, Persona::Design | Persona::Layout | Persona::Motion);
        }
        if persona == Persona::Photo {
            self.global()
                || matches!(
                    self,
                    Self::Undo
                        | Self::Redo
                        | Self::CopyAdjustments
                        | Self::PasteAdjustments
                        | Self::SelectAll
                        | Self::Fit
                        | Self::ActualSize
                        | Self::ZoomIn
                        | Self::ZoomOut
                )
        } else {
            !matches!(self, Self::CopyAdjustments | Self::PasteAdjustments)
        }
    }

    pub(super) fn global(self) -> bool {
        matches!(
            self,
            Self::Save
                | Self::SaveAs
                | Self::Open
                | Self::Place
                | Self::New
                | Self::Export
                | Self::Help
                | Self::ToggleKeyHud
                | Self::FocusCanvas
                | Self::NextDocument
                | Self::PreviousDocument
                | Self::CloseDocument
        )
    }
}

fn plain_paste_key(key: Key, mods: Modifiers) -> bool {
    key == Key::Paste || (key == Key::Insert && mods.shift)
}

pub(super) fn key_shortcut_for_persona(key:Key,mods:Modifiers,persona:Persona)->Option<Shortcut> {
    if persona==Persona::Pixel && key==Key::G && mods.alt && !mods.shift && (mods.ctrl||mods.command||mods.mac_cmd) {
        return Some(Shortcut::ToggleLayerClipping);
    }
    if persona==Persona::Pixel && key==Key::E && (mods.ctrl||mods.command||mods.mac_cmd) {
        return Some(match (mods.alt,mods.shift) {(true,true)=>Shortcut::StampVisible,(true,false)=>Shortcut::StampActive,(false,true)=>Shortcut::MergeVisible,(false,false)=>Shortcut::MergeActive});
    }
    key_shortcut(key,mods)
}

pub(super) fn key_shortcut(key: Key, mods: Modifiers) -> Option<Shortcut> {
    use Shortcut::*;
    // Clipboard-history pickers inject Shift+Insert after dismissing their UI.
    // The picker's Alt/Super may still be held; this always means ordinary Paste.
    if plain_paste_key(key, mods) {
        return Some(Paste);
    }
    if key == Key::F1 && mods.is_none() {
        return Some(Help);
    }
    if key == Key::F8 && mods.is_none() {
        return Some(FocusCanvas);
    }
    if key == Key::F9 && mods.is_none() { return Some(ToolPoints); }
    if !(mods.command || mods.ctrl || mods.mac_cmd) {
        return match (key, mods.shift, mods.alt) {
            (Key::Q, false, false) => Some(ToggleQuickMask),
            (Key::H, true, false) => Some(FlipHorizontal),
            (Key::V, true, false) => Some(FlipVertical),
            _ => None,
        };
    }
    if mods.alt {
        return match (key, mods.shift) {
            (Key::C, false) => Some(CopyStyle),
            (Key::V, false) => Some(PasteStyle),
            _ => None,
        };
    }
    Some(match (key, mods.shift) {
        (Key::Semicolon, false) => ToggleGuides,
        (Key::Slash, false) => ToggleKeyHud,
        (Key::Semicolon | Key::Colon, true) => ToggleSnapping,
        (Key::S, false) => Save,
        (Key::S, true) => SaveAs,
        (Key::O, false) => Open,
        (Key::P, true) => Place,
        (Key::N, false) => New,
        (Key::N, true) => NewPixelLayer,
        (Key::E, false) => Export,
        (Key::K, true) => CreateArtwork,
        (Key::Tab, false) => NextDocument,
        (Key::Tab, true) => PreviousDocument,
        (Key::W, false) => CloseDocument,
        (Key::Z, false) => Undo,
        (Key::Z, true) | (Key::Y, false) => Redo,
        (Key::C, false) => Copy,
        (Key::C, true) => CopyAdjustments,
        (Key::X, false) => Cut,
        (Key::V, false) => Paste,
        (Key::V, true) => PasteAdjustments,
        (Key::D, false) => Duplicate,
        (Key::T, false) => FreeTransform,
        (Key::A, false) => SelectAll,
        (Key::G, false) => Group,
        (Key::G, true) => Ungroup,
        (Key::Num8, false) => Combine,
        (Key::Num8, true) => Release,
        (Key::CloseBracket, false) => Forward,
        (Key::CloseBracket | Key::CloseCurlyBracket, true) => Front,
        (Key::OpenBracket, false) => Backward,
        (Key::OpenBracket | Key::OpenCurlyBracket, true) => Back,
        (Key::Num0, false) => Fit,
        (Key::Num1, false) => ActualSize,
        (Key::Plus | Key::Equals, _) => ZoomIn,
        (Key::Minus, false) => ZoomOut,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ShortcutFocus {
    Inactive,
    Modal,
    Popup,
    Field,
    Text,
    Canvas,
}

pub(super) fn held_modifiers(ctx: &egui::Context) -> Modifiers {
    ctx.input(|input| {
        if !input.focused
            || input
                .events
                .iter()
                .any(|event| matches!(event, Event::WindowFocused(false)))
        {
            Modifiers::NONE
        } else {
            input.modifiers
        }
    })
}

impl Studio {
    pub(super) fn shortcut_focus(&self, ctx: &egui::Context) -> ShortcutFocus {
        if !ctx.input(|input| input.focused) {
            ShortcutFocus::Inactive
        } else if self.pending_nav.is_some()
            || ctx.memory(|memory| memory.top_modal_layer().is_some())
        {
            ShortcutFocus::Modal
        } else if egui::Popup::is_any_open(ctx) {
            ShortcutFocus::Popup
        } else if ctx.memory(|memory| {
            memory.focused().is_some_and(|id| {
                id != egui::Id::new("studio-canvas") && id != egui::Id::new("studio-photo-canvas")
            })
        }) {
            ShortcutFocus::Field
        } else if !self.show_welcome && self.type_edit.is_some() && self.persona != Persona::Photo {
            ShortcutFocus::Text
        } else {
            ShortcutFocus::Canvas
        }
    }

    pub fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.memory(|memory| memory.focused().is_some_and(|id| {
            id != egui::Id::new("studio-canvas") && id != egui::Id::new("studio-photo-canvas")
        })) {
            ctx.input_mut(|input| {
                for event in &mut input.events {
                    if let Event::Key { modifiers, .. } = event {
                        modifiers.command |= modifiers.ctrl || modifiers.mac_cmd;
                    }
                }
            });
        }
        let events = ctx.input(|i| i.events.clone());
        let final_modifiers = held_modifiers(ctx);
        // Clipboard events have no modifier field. Replay modifier changes in order,
        // retaining the previous frame's state when a held chord spans frames.
        let mut modifiers = ctx.data_mut(|data| {
            let id = egui::Id::new("studio-shortcut-modifiers");
            let previous = data.get_temp::<Modifiers>(id).unwrap_or(final_modifiers);
            data.insert_temp(id, final_modifiers);
            previous
        });
        let focus = self.shortcut_focus(ctx);
        if focus != ShortcutFocus::Text {
            self.cancel_type_ime();
        }
        if matches!(
            focus,
            ShortcutFocus::Inactive | ShortcutFocus::Modal | ShortcutFocus::Popup
        ) {
            return;
        }
        let field_focused = focus == ShortcutFocus::Field;
        let mut consumed = Vec::new();
        for (index, event) in events.iter().enumerate() {
            if focus == ShortcutFocus::Text && self.type_ime_event(event) {
                consumed.push(index);
                continue;
            }
            let shortcut = match event {
                Event::ModifiersChanged(m) => {
                    modifiers = *m;
                    continue;
                }
                Event::WindowFocused(false) => {
                    modifiers = Modifiers::NONE;
                    continue;
                }
                Event::Key {
                    key,
                    physical_key,
                    modifiers: pressed_modifiers,
                    pressed: true,
                    ..
                } => {
                    // The retained native press is also the reliable modifier
                    // snapshot for its following Copy/Cut/Paste event.
                    modifiers = *pressed_modifiers;
                    let key = if pressed_modifiers.shift
                        && (pressed_modifiers.ctrl || pressed_modifiers.command)
                        && *physical_key == Some(Key::Num8)
                    {
                        Key::Num8
                    } else {
                        *key
                    };
                    key_shortcut_for_persona(key, *pressed_modifiers,self.persona)
                }
                Event::Copy => Some(if modifiers.alt {
                    Shortcut::CopyStyle
                } else if modifiers.shift && self.persona == Persona::Photo {
                    Shortcut::CopyAdjustments
                } else {
                    Shortcut::Copy
                }),
                Event::Cut => Some(Shortcut::Cut),
                Event::Paste(_) => Some(
                    if index.checked_sub(1).is_some_and(|previous| {
                        matches!(&events[previous], Event::Key { key, modifiers, pressed: true, .. }
                        if plain_paste_key(*key, *modifiers))
                    }) {
                        Shortcut::Paste
                    } else if modifiers.alt {
                        Shortcut::PasteStyle
                    } else if modifiers.shift && self.persona == Persona::Photo {
                        Shortcut::PasteAdjustments
                    } else {
                        Shortcut::Paste
                    },
                ),
                _ => None,
            };
            if focus == ShortcutFocus::Text && self.type_typography_event(event) {
                consumed.push(index);
                continue;
            }
            if let Some(shortcut) = shortcut {
                if (field_focused && !shortcut.global()) || !shortcut.available(self.persona) {
                    continue;
                }
                // egui-winit retains the key press immediately before its native
                // clipboard event. Dispatch that pair once, using the latter's
                // payload; an empty clipboard leaves the key press usable alone.
                if matches!(event, Event::Key { .. })
                    && matches!(
                        (shortcut, events.get(index + 1)),
                        (
                            Shortcut::Copy | Shortcut::CopyStyle | Shortcut::CopyAdjustments,
                            Some(Event::Copy)
                        ) | (Shortcut::Cut, Some(Event::Cut))
                            | (
                                Shortcut::Paste | Shortcut::PasteStyle | Shortcut::PasteAdjustments,
                                Some(Event::Paste(_))
                            )
                    )
                {
                    consumed.push(index);
                    continue;
                }
                let payload = match event {
                    Event::Paste(text) => Some(text.as_str()),
                    _ => None,
                };
                if focus == ShortcutFocus::Text {
                    self.cancel_type_ime();
                }
                if focus == ShortcutFocus::Text && !shortcut.global() {
                    self.type_shortcut(ctx, shortcut, payload);
                } else {
                    if shortcut == Shortcut::Duplicate
                        && self.persona == Persona::Pixel
                        && modifiers.ctrl
                        && !modifiers.mac_cmd
                        && self.pixel_sel.is_some()
                    {
                        self.set_pixel_sel(None);
                    } else {
                        self.run_shortcut(ctx, shortcut, payload);
                    }
                }
                consumed.push(index);
            } else if focus == ShortcutFocus::Text {
                if self.type_event(event) {
                    consumed.push(index);
                }
            } else if !field_focused && !self.show_welcome
                && let Event::Key {
                    key,
                    modifiers,
                    pressed: true,
                    repeat,
                    ..
                } = event
                && !(modifiers.ctrl || modifiers.command || modifiers.alt || modifiers.mac_cmd)
                && self.canvas_key(ctx, *key, modifiers.shift, *repeat)
            {
                consumed.push(index);
            }
        }
        // The widgets rendered later in this frame must not also act on shortcuts
        // handled by the canvas. Do not hold an egui input lock while dispatching.
        ctx.input_mut(|input| {
            let mut index = 0;
            input.events.retain(|_| {
                let keep = !consumed.contains(&index);
                index += 1;
                keep
            });
        });
    }

    fn run_shortcut(&mut self, ctx: &egui::Context, shortcut: Shortcut, payload: Option<&str>) {
        match shortcut {
            Shortcut::CreateArtwork => crate::ui::keyboard_authoring::open(ctx, self),
            Shortcut::ToolPoints => crate::ui::keyboard_tools::open(ctx, self),
            Shortcut::NewPixelLayer => self.add_layer(true),
            Shortcut::ToggleQuickMask => {if let Err(error)=self.set_quick_mask(self.doc.quick_mask.is_none()){self.status=error;}},
            Shortcut::NextDocument | Shortcut::PreviousDocument => {
                self.ensure_tabs();
                let count = self.tab_count();
                let index = if shortcut == Shortcut::NextDocument {
                    (self.active_tab + 1) % count
                } else {
                    (self.active_tab + count - 1) % count
                };
                self.switch_tab(index);
                ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("studio-canvas")));
            }
            Shortcut::CloseDocument => self.request_close_tab(self.active_tab),
            Shortcut::FocusCanvas => ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(
                if self.persona == Persona::Photo { "studio-photo-canvas" } else { "studio-canvas" }
            ))),
            Shortcut::FlipHorizontal => self.flip_selection(true),
            Shortcut::FlipVertical => self.flip_selection(false),
            Shortcut::ToggleGuides => self.toggle_guides(),
            Shortcut::ToggleKeyHud => self.show_key_hud = !self.show_key_hud,
            Shortcut::FreeTransform => {if self.persona==Persona::Pixel {self.begin_pixel_edit(super::pixel_edit::ModeKind::Transform);}else{self.free_transform();}},
            Shortcut::ToggleSnapping => self.toggle_snapping(),
            Shortcut::Save => self.save(),
            Shortcut::SaveAs => self.save_as(),
            Shortcut::Open => {
                self.commit_type_edit();
                self.open();
            }
            Shortcut::Place => {
                self.commit_type_edit();
                self.begin_place();
            }
            Shortcut::New => self.new_tab(),
            Shortcut::MergeActive|Shortcut::MergeVisible|Shortcut::StampActive|Shortcut::StampVisible => {
                if let Some(kind)=self.pixel_merge_shortcut(matches!(shortcut,Shortcut::MergeVisible|Shortcut::StampVisible)) {
                    crate::ui::layer_merge::start(ctx,self,if matches!(shortcut,Shortcut::StampActive|Shortcut::StampVisible) {kind.stamp()} else {kind});
                }
            }
            Shortcut::ToggleLayerClipping => {
                let clipped = self.active_layer.and_then(|i| self.doc.layers.get(i)).is_some_and(|l| l.clipped);
                self.set_layer_clipping(None, !clipped);
            }
            Shortcut::Export => {
                self.commit_type_edit();
                if self.persona == Persona::Photo {
                    crate::ui::photo::export_developed(ctx, self, "png");
                } else {
                    crate::ui::export_dialog::open(ctx, self, crate::export::Format::Png, false);
                }
            }
            Shortcut::Undo => self.undo(),
            Shortcut::Redo => self.redo(),
            Shortcut::Copy => self.copy_selection(ctx),
            Shortcut::Cut => self.cut_selection(ctx),
            Shortcut::Paste => self.request_clipboard_paste(ctx, payload),
            Shortcut::CopyStyle => {
                self.copy_style();
                // Publishing the style makes it portable between windows.
                if let Some(style) = &self.style_clip
                    && let Ok(json) = serde_json::to_string(style)
                {
                    ctx.copy_text(format!("omadesign-style:{json}"));
                }
            }
            Shortcut::PasteStyle => {
                if let Some(json) = payload.and_then(|p| p.strip_prefix("omadesign-style:"))
                    && let Ok(style) = serde_json::from_str(json)
                {
                    self.style_clip = Some(style);
                }
                self.paste_style();
            }
            Shortcut::CopyAdjustments => crate::ui::photo::copy_adjustments(self),
            Shortcut::PasteAdjustments => crate::ui::photo::paste_adjustments(ctx, self),
            Shortcut::Duplicate => self.duplicate_selection(),
            Shortcut::SelectAll => {
                if self.persona == Persona::Photo {
                    if !self.photo.is_batching() {
                        self.photo.select_all_images();
                    }
                } else if self.persona == Persona::Pixel {
                    self.select_all_pixels();
                } else {
                    self.select_all();
                }
            }
            Shortcut::Group => self.group_selected(),
            Shortcut::Ungroup => self.ungroup_selected(),
            Shortcut::Combine => self.combine_selected(),
            Shortcut::Release => self.release_compound(),
            Shortcut::Forward => self.bring_forward(),
            Shortcut::Front => self.bring_to_front(),
            Shortcut::Backward => self.send_backward(),
            Shortcut::Back => self.send_to_back(),
            Shortcut::Fit => self.fit_view(),
            Shortcut::ActualSize => {
                if self.persona == Persona::Photo {
                    self.photo.view_scale = 1.0 / self.photo.fit_scale.max(f32::EPSILON);
                    self.photo.view_offset = egui::Vec2::ZERO;
                } else {
                    self.view.scale = 1.0;
                    self.mark();
                }
            }
            Shortcut::ZoomIn | Shortcut::ZoomOut => {
                let factor = if shortcut == Shortcut::ZoomIn {
                    1.25
                } else {
                    1.0 / 1.25
                };
                if self.persona == Persona::Photo {
                    self.photo.view_scale = (self.photo.view_scale * factor).clamp(0.1, 8.0);
                } else {
                    self.zoom_by(factor, self.canvas_zoom_anchor());
                }
            }
            Shortcut::Help => self.show_shortcuts = !self.show_shortcuts,
        }
    }

    fn type_shortcut(&mut self, ctx: &egui::Context, shortcut: Shortcut, payload: Option<&str>) {
        match shortcut {
            Shortcut::FreeTransform => {if self.persona==Persona::Pixel {self.begin_pixel_edit(super::pixel_edit::ModeKind::Transform);}else{self.free_transform();}},
            Shortcut::Copy | Shortcut::Cut => {
                let (lo, hi) = self.type_sel_range();
                if lo == hi {
                    return;
                }
                if let Some(run)=self.selected_type() {
                    let copied=crate::clipboard::type_style::RichText::from_run(&run,lo,hi);
                    #[cfg(test)]
                    let _guard = crate::clipboard::type_style::use_test_clipboard();
                    #[cfg(test)]
                    ctx.copy_text(copied.text.clone());
                    if let Err(error)=crate::clipboard::type_style::write(&copied) {
                        ctx.copy_text(copied.text.clone()); self.status=error;
                    }
                    if shortcut==Shortcut::Cut {self.type_delete_range(lo,hi);}
                }
            }
            Shortcut::Paste => self.request_type_clipboard_paste(ctx,payload),
            Shortcut::SelectAll => {
                let count = self
                    .live_type_mut()
                    .map_or(0, |run| run.content.chars().count());
                if let Some(edit) = &mut self.type_edit {
                    edit.anchor = 0;
                    edit.caret = count;
                    edit.pending_style = None;
                }
            }
            Shortcut::Undo | Shortcut::Redo => {
                self.commit_type_edit();
                self.run_shortcut(ctx, shortcut, None);
            }
            _ => {}
        }
    }

    fn type_typography_event(&mut self,event:&Event)->bool {
        let Event::Key{key,modifiers,pressed:true,..}=event else{return false;};
        if (modifiers.ctrl||modifiers.command)&&modifiers.shift&&!modifiers.alt {
            use crate::geom::{TextAlign,LastLine};
            let align=match key {Key::L=>TextAlign::Start,Key::C=>TextAlign::Center,Key::R=>TextAlign::End,Key::J=>TextAlign::Justify{last:LastLine::Start},Key::F=>TextAlign::Justify{last:LastLine::Justify},Key::Minus=>{self.type_insert("\u{ad}");return true;},_=>return false};
            self.patch_paragraph(|p|p.align=align);return true;
        }
        if modifiers.alt && !modifiers.mac_cmd {
            let edit=self.type_edit.clone().unwrap();let (a,b)=(edit.caret.min(edit.anchor),edit.caret.max(edit.anchor));
            let multiplier=if modifiers.ctrl||modifiers.command{5.}else{1.};
            if (modifiers.ctrl||modifiers.command)&&*key==Key::Q {
                self.patch_character(|s|s.tracking=Some(0.));
                self.patch_type(|run|run.manual_kern.retain(|at,_|if a==b{*at!=a}else{*at<a||*at>b}));return true;
            }
            match key {
                Key::ArrowLeft|Key::ArrowRight if !modifiers.shift=>{
                    let delta=self.startup_preferences.tracking_step.max(1) as f32*multiplier*if *key==Key::ArrowLeft{-1.}else{1.};
                    if a==b {if a>0 && a<self.selected_type().map_or(0,|r|r.content.chars().count()) {self.patch_type(|run|{let value=run.manual_kern.entry(a).or_default();*value=(*value+delta).clamp(-1000.,10000.);});}}
                    else {let run=self.selected_type().unwrap();self.patch_character(|s|s.tracking=Some((s.tracking.unwrap_or(run.tracking/run.px.max(1.)*1000.)+delta).clamp(-1000.,10000.)));}
                    return true;
                }
                Key::ArrowUp|Key::ArrowDown=>{
                    if modifiers.shift {
                        let delta=self.startup_preferences.baseline_step.max(1) as f32*if *key==Key::ArrowUp{1.}else{-1.};
                        self.patch_character(|s|s.baseline_shift=Some(s.baseline_shift.unwrap_or(0.)+delta));
                    } else {
                        let delta=self.startup_preferences.leading_step.max(1) as f32*if *key==Key::ArrowUp{-1.}else{1.};
                        let run=self.selected_type().unwrap();self.patch_character(|s|{let current=s.leading.map_or(run.line_height(),|l|l.pixels(run.px));s.leading=Some(crate::geom::Leading::Fixed((current+delta).max(1.)));});
                    }
                    return true;
                }
                _=>{}
            }
        }
        false
    }

    fn type_event(&mut self, event: &Event) -> bool {
        match event {
            Event::Text(text) => self.type_insert(text),
            Event::Key {
                key,
                modifiers,
                pressed: true,
                ..
            } if !(modifiers.command || modifiers.ctrl || modifiers.alt || modifiers.mac_cmd) => {
                let caret = self.type_edit.as_ref().map_or(0, |edit| edit.caret);
                match key {
                    Key::Escape => {
                        self.commit_type_edit();
                        self.tool = Tool::Select;
                    }
                    Key::Enter => self.type_insert("\n"),
                    Key::Backspace => self.type_backspace(),
                    Key::Delete => self.type_delete_fwd(),
                    Key::ArrowLeft => {
                        self.type_move_caret(caret.saturating_sub(1), modifiers.shift)
                    }
                    Key::ArrowRight => self.type_move_caret(caret + 1, modifiers.shift),
                    Key::Home | Key::ArrowUp | Key::End | Key::ArrowDown => {
                        if let Some(run) = self.live_type_mut() {
                            let target = if matches!(key, Key::Home | Key::ArrowUp) {
                                run.content
                                    .chars()
                                    .take(caret)
                                    .enumerate()
                                    .filter_map(|(i, ch)| (ch == '\n').then_some(i + 1))
                                    .last()
                                    .unwrap_or(0)
                            } else {
                                run.content
                                    .chars()
                                    .enumerate()
                                    .skip(caret)
                                    .find_map(|(i, ch)| (ch == '\n').then_some(i))
                                    .unwrap_or_else(|| run.content.chars().count())
                            };
                            self.type_move_caret(target, modifiers.shift);
                        }
                    }
                    _ => return false,
                }
            }
            _ => return false,
        }
        true
    }

    fn canvas_key(&mut self, ctx: &egui::Context, key: Key, shift: bool, repeat: bool) -> bool {
        if self.persona == Persona::Photo {
            if self.photo.is_batching() {
                return false;
            }
            if matches!(key, Key::PageUp | Key::PageDown) && !self.photo.images.is_empty() {
                let count = self.photo.images.len();
                let index = match (self.photo.selected, key == Key::PageUp) {
                    (Some(0), true) | (None, true) => count - 1,
                    (Some(i), true) => (i - 1).min(count - 1),
                    (Some(i), false) => (i + 1) % count,
                    (None, false) => 0,
                };
                self.photo.select_with(index, false, shift);
                return true;
            }
            if matches!(key, Key::Enter | Key::Escape) {
                if let Some((start, cur)) = self.photo.crop_drag.take() {
                    if key == Key::Enter {
                        self.commit_photo_crop(start, cur);
                    } else {
                        self.photo.status = "Crop cancelled".into();
                    }
                }
                return true;
            }
            let tool = match (key, shift) {
                (Key::H, false) => Tool::Hand,
                (Key::Z, false) => Tool::Zoom,
                (Key::C, false) => Tool::Crop,
                (Key::I, false) => Tool::Eyedropper,
                _ => return false,
            };
            self.set_tool(tool);
            return true;
        }
        if self.persona == Persona::Motion {
            match key {
                Key::Space => {
                    self.playing = !self.playing;
                    self.status = if self.playing { "play" } else { "pause" }.into();
                    return true;
                }
                Key::K => {
                    self.key_selection(Ease::EaseInOut);
                    return true;
                }
                Key::Home => {
                    self.playhead = 0.0;
                    self.playing = false;
                    return true;
                }
                Key::End => {
                    self.playhead = self.doc.motion.duration;
                    self.playing = false;
                    return true;
                }
                _ => {}
            }
        }
        if self.pixel_edit_key(key) { return true; }
        if !repeat && key == Key::Enter && self.op.is_none() && self.pending_place.is_none()
            && self.free_transform.is_none() && self.deformation.is_none()
        {
            if self.tool == Tool::Select && self.edit_keyboard_text() { return true; }
            if super::keyboard_authoring::ArtworkKind::for_tool(self.tool).is_some() {
                crate::ui::keyboard_authoring::open(ctx, self);
                return true;
            }
        }
        if matches!(key, Key::PageUp | Key::PageDown) {
            self.cycle_keyboard_artwork(key == Key::PageUp, shift);
            return true;
        }
        if self.deformation.is_some() && matches!(key, Key::Escape | Key::Enter) {
            self.end_deform(key == Key::Escape);
            return true;
        }
        if self.free_transform.is_some() && matches!(key, Key::Escape | Key::Enter) {
            self.finish_free_transform(key == Key::Escape);
            return true;
        }
        let step = if shift { 10.0 } else { 1.0 };
        match key {
            Key::Delete | Key::Backspace => {
                if repeat {
                    if self.tool == Tool::Node && !self.node_sel.is_empty() {
                        self.delete_node();
                    } else {
                        self.remove_selected_motion();
                    }
                } else {
                    self.delete_selection();
                }
            }
            Key::Escape => {
                if self.cancel_artboard_gesture() { return true; }
                if self.pending_item_mask.take().is_some() {
                    self.status = "Mask cancelled".into();
                    return true;
                }
                self.end_pixel_stroke(true);
                if self.pending_place.is_some() {
                    self.cancel_place();
                    self.op = None;
                    return true;
                }
                if let Some(Op::Pen {
                    anchors, source, ..
                }) = &mut self.op
                {
                    if anchors.len() > 1 {
                        anchors.pop();
                        self.sync_pen_source();
                        self.status = "point removed".into();
                        return true;
                    }
                    if let Some((li, id, orig)) = source.clone()
                        && let Some(shape) = self.doc.find_shape_mut(li, id)
                    {
                        shape.geom = orig;
                    }
                    self.mark();
                }
                self.op = None;
                self.bool_pick = None;
                if self.pixel_sel.is_some() {
                    self.set_pixel_sel(None);
                    return true;
                }
            }
            Key::Enter => {
                if self.pending_place.is_some() {
                    self.commit_place_at(Pt::new(self.doc.width * 0.5, self.doc.height * 0.5));
                    return true;
                }
                match self.op.take() {
                    Some(Op::Pen {
                        anchors, source, ..
                    }) => self.finish_pen(anchors, false, source),
                    Some(Op::CropPhoto { start, cur }) => self.commit_photo_crop(start, cur),
                    other => self.op = other,
                }
            }
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown
                if self.pixel_sel.is_some()
                    && matches!(
                        self.tool,
                        Tool::Marquee | Tool::EllipseMarquee | Tool::Lasso | Tool::Wand
                    ) =>
            {
                let px = if shift { 10 } else { 1 };
                let (dx, dy) = match key {
                    Key::ArrowLeft => (-px, 0),
                    Key::ArrowRight => (px, 0),
                    Key::ArrowUp => (0, -px),
                    _ => (0, px),
                };
                self.nudge_pixel_sel(dx, dy);
            }
            Key::ArrowLeft => self.nudge_keyboard_artwork(-step, 0.0),
            Key::ArrowRight => self.nudge_keyboard_artwork(step, 0.0),
            Key::ArrowUp => self.nudge_keyboard_artwork(0.0, -step),
            Key::ArrowDown => self.nudge_keyboard_artwork(0.0, step),
            Key::X => self.swap_fill_stroke(),
            Key::D => self.style = Style::default(),
            Key::OpenBracket | Key::OpenCurlyBracket => {
                if shift {
                    self.brush.hardness = (self.brush.hardness - 0.08).max(0.0);
                } else {
                    self.brush.size = (self.brush.size - 2.0).max(1.0);
                }
            }
            Key::CloseBracket | Key::CloseCurlyBracket => {
                if shift {
                    self.brush.hardness = (self.brush.hardness + 0.08).min(1.0);
                } else {
                    self.brush.size = (self.brush.size + 2.0).min(256.0);
                }
            }
            _ => {
                let tool = match (key, shift, self.persona) {
                    (Key::A, true, Persona::Layout) => {
                        self.auto_layout_selection();
                        return true;
                    }
                    (Key::M, true, Persona::Pixel) => Tool::Marquee,
                    (Key::J, true, Persona::Pixel) => Tool::Heal,
                    (Key::O, true, Persona::Pixel) => Tool::EllipseMarquee,
                    (Key::O, true, Persona::Design) => Tool::Artboard,
                    (Key::F, false, Persona::Layout) => Tool::Frame,
                    (Key::V, false, _) => Tool::Select,
                    (Key::A, false, _) => Tool::Node,
                    (Key::P, false, _) => Tool::Pen,
                    (Key::N, false, _) => Tool::Pencil,
                    (Key::R, false, _) => Tool::Rect,
                    (Key::O, false, _) => Tool::Ellipse,
                    (Key::Y, false, _) => Tool::Polygon,
                    (Key::S, false, Persona::Design | Persona::Layout) => Tool::Star,
                    (Key::L, false, Persona::Pixel) => Tool::Lasso,
                    (Key::L, true, Persona::Pixel) => Tool::BezierLasso,
                    (Key::L, false, _) => Tool::Line,
                    (Key::T, false, _) => Tool::Text,
                    (Key::G, false, _) => Tool::Gradient,
                    (Key::I, false, _) => Tool::Eyedropper,
                    (Key::U, false, _) => Tool::Trace,
                    (Key::B, false, _) => Tool::Brush,
                    (Key::E, false, _) => Tool::Eraser,
                    (Key::K, false, _) => Tool::Fill,
                    (Key::J, false, _) => Tool::Clone,
                    (Key::M, false, Persona::Pixel) => Tool::Smudge,
                    (Key::C, false, _) => Tool::Crop,
                    (Key::W, false, _) => Tool::Wand,
                    (Key::Q, true, Persona::Pixel) => Tool::BezierLasso,
                    (Key::Q, false, _) => Tool::Lasso,
                    (Key::H, false, _) => Tool::Hand,
                    (Key::Z, false, _) => Tool::Zoom,
                    _ => return false,
                };
                if !tool.in_persona(self.persona) {
                    return false;
                }
                self.set_tool(tool);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        ctx
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn frame(
        ctx: &egui::Context,
        studio: &mut Studio,
        events: Vec<Event>,
    ) -> Vec<egui::OutputCommand> {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                studio.handle_shortcuts(ui.ctx());
            },
        );
        output.textures_delta.clear();
        output.platform_output.commands
    }

    #[test]
    fn welcome_keeps_return_and_escape_for_the_browser() {
        let ctx = egui::Context::default();
        let mut studio = Studio::new();
        assert!(studio.show_welcome);
        for keycode in [Key::Enter, Key::Escape, Key::Delete] {
            frame(&ctx, &mut studio, vec![key(keycode, Modifiers::NONE)]);
            assert!(ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Key {key, pressed:true,..} if *key==keycode))));
        }
    }

    fn add_rectangle(studio: &mut Studio, x: f32) -> u64 {
        let shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(x, 20.0),
                size: Pt::new(20.0, 30.0),
                radius: 0.0,
            },
            Style::default(),
        );
        let id = shape.id;
        studio.commit(Cmd::AddShape { layer: 1, shape });
        studio.selection = vec![(1, id)];
        studio.show_welcome = false;
        id
    }

    fn copied(commands: Vec<egui::OutputCommand>) -> String {
        commands
            .into_iter()
            .find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text),
                _ => None,
            })
            .expect("native clipboard output")
    }

    fn count(studio: &Studio) -> usize {
        studio.doc.layers[1].kind.shapes().unwrap().len()
    }

    #[test]
    fn flip_shortcuts_are_canvas_only_and_preserve_tools_and_typing() {
        assert_eq!(key_shortcut(Key::H, Modifiers::SHIFT), Some(Shortcut::FlipHorizontal));
        assert_eq!(key_shortcut(Key::V, Modifiers::SHIFT), Some(Shortcut::FlipVertical));
        assert_eq!(key_shortcut(Key::V, Modifiers::SHIFT | Modifiers::CTRL), Some(Shortcut::PasteAdjustments));
        assert_eq!(key_shortcut(Key::H, Modifiers::NONE), None);
        assert_eq!(key_shortcut(Key::V, Modifiers::NONE), None);
        assert_eq!(key_shortcut(Key::H, Modifiers::SHIFT | Modifiers::ALT), None);
        for persona in [Persona::Design, Persona::Layout, Persona::Motion] {
            let ctx = context();
            let mut studio = Studio::new();
            let first = add_rectangle(&mut studio, 10.0);
            let second = add_rectangle(&mut studio, 70.0);
            studio.persona = persona;
            studio.selection = vec![(1, first), (1, second)];
            let before = studio.doc.clone();
            let history = studio.history.len();
            frame(&ctx, &mut studio, vec![key(Key::H, Modifiers::SHIFT)]);
            assert_eq!(studio.history.len(), history + 1);
            assert!(studio.doc.find_shape(1, first).unwrap().world_bbox().min.x > 50.0);
            studio.undo();
            assert_eq!(crate::project::encode(&studio.doc).unwrap(), crate::project::encode(&before).unwrap());
            studio.redo();
            assert!(studio.doc.find_shape(1, first).unwrap().world_bbox().min.x > 50.0);
            frame(&ctx, &mut studio, vec![key(Key::H, Modifiers::NONE)]);
            assert_eq!(studio.tool, Tool::Hand);
            frame(&ctx, &mut studio, vec![key(Key::V, Modifiers::NONE)]);
            assert_eq!(studio.tool, Tool::Select);
        }
        assert!(!Shortcut::FlipHorizontal.available(Persona::Photo));
        assert!(!Shortcut::FlipVertical.available(Persona::Pixel));
        let ctx = context();
        let mut studio = Studio::new();
        add_rectangle(&mut studio, 10.0);
        studio.place_text(Pt::new(60.0, 80.0));
        frame(&ctx, &mut studio, vec![key(Key::H, Modifiers::SHIFT), Event::Text("H".into()), key(Key::V, Modifiers::SHIFT), Event::Text("V".into())]);
        assert_eq!(studio.live_type_mut().unwrap().content, "HV");
    }

    #[test]
    fn history_paste_and_control_command_keys_route_to_plain_paste() {
        for (key, modifiers) in [
            (Key::Insert, Modifiers::SHIFT),
            (Key::Insert, Modifiers::SHIFT | Modifiers::ALT),
            (Key::Paste, Modifiers::NONE),
            (Key::Paste, Modifiers::ALT | Modifiers::SHIFT),
            (Key::V, Modifiers::CTRL),
            (Key::V, Modifiers::COMMAND),
            (
                Key::V,
                Modifiers {
                    mac_cmd: true,
                    ..Modifiers::NONE
                },
            ),
        ] {
            assert_eq!(key_shortcut(key, modifiers), Some(Shortcut::Paste));
        }
        assert_eq!(key_shortcut(Key::Insert, Modifiers::NONE), None);
    }

    #[test]
    fn native_history_paste_pairs_insert_once_despite_picker_modifiers() {
        for (paste_key, modifiers) in [
            (Key::Insert, Modifiers::SHIFT),
            (Key::Insert, Modifiers::SHIFT | Modifiers::ALT),
            (Key::Paste, Modifiers::ALT | Modifiers::SHIFT),
            (
                Key::V,
                Modifiers {
                    mac_cmd: true,
                    ..Modifiers::NONE
                },
            ),
        ] {
            let ctx = context();
            let mut studio = Studio::new();
            let original = add_rectangle(&mut studio, 42.0);
            let payload = copied(frame(&ctx, &mut studio, vec![Event::Copy]));
            let history = studio.history.len();
            frame(
                &ctx,
                &mut studio,
                vec![
                    Event::ModifiersChanged(Modifiers::ALT),
                    key(paste_key, modifiers),
                    Event::Paste(payload),
                    Event::ModifiersChanged(Modifiers::NONE),
                ],
            );
            assert_eq!(count(&studio), 2, "{paste_key:?} {modifiers:?}");
            assert_eq!(studio.history.len(), history + 1);
            assert_ne!(studio.selection[0].1, original);
            studio.undo();
            assert_eq!(count(&studio), 1);
        }
    }

    #[test]
    fn image_only_history_key_requests_native_paste_and_photo_ignores_it() {
        for (paste_key, modifiers) in [
            (Key::Insert, Modifiers::SHIFT | Modifiers::ALT),
            (Key::Paste, Modifiers::ALT),
        ] {
            let mut studio = Studio::new();
            frame(&context(), &mut studio, vec![key(paste_key, modifiers)]);
            assert_eq!(
                studio.clipboard_jobs.len(),
                1,
                "An image clipboard has no Event::Paste text"
            );
            assert_eq!(studio.status, "Pasting…");

            let mut photo = Studio::new();
            photo.persona = Persona::Photo;
            frame(
                &context(),
                &mut photo,
                vec![
                    key(paste_key, modifiers),
                    Event::Paste("History text".into()),
                ],
            );
            assert!(photo.clipboard_jobs.is_empty());
            assert!(photo.photo.copied_adjustments.is_none());
            assert!(!photo.photo.status.contains("Copy adjustments"));
        }
    }

    #[test]
    fn every_command_chord_routes_with_its_own_modifiers() {
        use Shortcut::*;
        let ctrl = Modifiers::CTRL;
        let shift = Modifiers::CTRL | Modifiers::SHIFT;
        let alt = Modifiers::CTRL | Modifiers::ALT;
        let cases = [
            (Key::S, ctrl, Save),
            (Key::S, shift, SaveAs),
            (Key::O, ctrl, Open),
            (Key::P, shift, Place),
            (Key::N, ctrl, New),
            (Key::E, ctrl, Export),
            (Key::Z, ctrl, Undo),
            (Key::Z, shift, Redo),
            (Key::Y, ctrl, Redo),
            (Key::C, ctrl, Copy),
            (Key::X, ctrl, Cut),
            (Key::V, ctrl, Paste),
            (Key::C, alt, CopyStyle),
            (Key::C, shift, CopyAdjustments),
            (Key::V, alt, PasteStyle),
            (Key::V, shift, PasteAdjustments),
            (Key::D, ctrl, Duplicate),
            (Key::T, ctrl, FreeTransform),
            (Key::A, ctrl, SelectAll),
            (Key::G, ctrl, Group),
            (Key::G, shift, Ungroup),
            (Key::Num8, ctrl, Combine),
            (Key::Num8, shift, Release),
            (Key::CloseBracket, ctrl, Forward),
            (Key::CloseBracket, shift, Front),
            (Key::CloseCurlyBracket, shift, Front),
            (Key::OpenBracket, ctrl, Backward),
            (Key::OpenBracket, shift, Back),
            (Key::OpenCurlyBracket, shift, Back),
            (Key::Num0, ctrl, Fit),
            (Key::Num1, ctrl, ActualSize),
            (Key::Plus, shift, ZoomIn),
            (Key::Equals, ctrl, ZoomIn),
            (Key::Equals, shift, ZoomIn),
            (Key::Minus, ctrl, ZoomOut),
            (Key::F1, Modifiers::NONE, Help),
            (Key::Slash, ctrl, ToggleKeyHud),
            (Key::Semicolon, ctrl, ToggleGuides),
            (Key::Semicolon, shift, ToggleSnapping),
            (Key::Colon, shift, ToggleSnapping),
        ];
        for (key, modifiers, expected) in cases {
            assert_eq!(
                key_shortcut(key, modifiers),
                Some(expected),
                "{modifiers:?} {key:?}"
            );
            if modifiers.ctrl {
                let command = Modifiers {
                    ctrl: false,
                    command: true,
                    mac_cmd: true,
                    ..modifiers
                };
                assert_eq!(
                    key_shortcut(key, command),
                    Some(expected),
                    "command {key:?}"
                );
            }
        }
        for key in [
            Key::S,
            Key::O,
            Key::N,
            Key::E,
            Key::D,
            Key::A,
            Key::G,
            Key::Z,
            Key::Num0,
        ] {
            assert_eq!(
                key_shortcut(key, alt),
                None,
                "unassigned Alt chord must not fire {key:?}"
            );
        }
    }

    #[test]
    fn precision_chords_toggle_state_and_healing_keeps_its_shift_variant() {
        let ctx = context();
        let mut studio = Studio::new();
        studio.show_welcome = false;
        let guides = studio.doc.ruler.guides_visible;
        let snap = studio.snap.enabled;
        frame(
            &ctx,
            &mut studio,
            vec![
                key(Key::Semicolon, Modifiers::CTRL),
                Event::ModifiersChanged(Modifiers::NONE),
            ],
        );
        assert_eq!(studio.doc.ruler.guides_visible, !guides);
        frame(
            &ctx,
            &mut studio,
            vec![
                key(Key::Colon, Modifiers::CTRL | Modifiers::SHIFT),
                Event::ModifiersChanged(Modifiers::NONE),
            ],
        );
        assert_eq!(studio.snap.enabled, !snap);
        frame(
            &ctx,
            &mut studio,
            vec![key(Key::Semicolon, Modifiers::CTRL | Modifiers::SHIFT)],
        );
        assert_eq!(studio.snap.enabled, snap);
        studio.persona = Persona::Pixel;
        frame(&ctx, &mut studio, vec![key(Key::J, Modifiers::SHIFT)]);
        assert_eq!(studio.tool, Tool::Heal);
        frame(&ctx, &mut studio, vec![key(Key::J, Modifiers::NONE)]);
        assert_eq!(studio.tool, Tool::Clone);
    }

    #[test]
    fn free_transform_chord_preserves_the_selected_artwork_and_commits_live_type() {
        let ctx = context();
        let mut studio = Studio::new();
        let id = add_rectangle(&mut studio, 10.0);
        studio.tool = Tool::Node;
        let before = studio.doc.find_shape(1, id).unwrap().clone();
        let history = studio.history.len();
        frame(
            &ctx,
            &mut studio,
            vec![
                key(Key::T, Modifiers::CTRL),
                Event::ModifiersChanged(Modifiers::NONE),
            ],
        );
        assert_eq!(studio.tool, Tool::Select);
        assert_eq!(studio.selection, vec![(1, id)]);
        assert_eq!(studio.doc.find_shape(1, id), Some(&before));
        assert_eq!(studio.history.len(), history);
        studio.place_text(Pt::new(60.0, 80.0));
        studio.type_insert("Make it yours");
        let text = studio.primary().unwrap();
        frame(&ctx, &mut studio, vec![key(Key::T, Modifiers::CTRL)]);
        assert!(studio.type_edit.is_none());
        assert_eq!(studio.tool, Tool::Select);
        let Geom::Text(run) = &studio.doc.find_shape(text.0, text.1).unwrap().geom else {
            panic!("live text stays text")
        };
        assert_eq!(run.content, "Make it yours");
    }

    #[test]
    fn native_clipboard_events_copy_cut_paste_and_preserve_undo() {
        let ctx = context();
        let mut studio = Studio::new();
        let first = add_rectangle(&mut studio, 10.0);
        let payload = copied(frame(
            &ctx,
            &mut studio,
            vec![
                Event::ModifiersChanged(Modifiers::CTRL),
                key(Key::C, Modifiers::CTRL),
                Event::Copy,
                Event::ModifiersChanged(Modifiers::NONE),
            ],
        ));
        assert!(payload.starts_with(Studio::CLIP_PREFIX));
        assert_eq!(studio.clipboard[0].id, first);
        let history = studio.history.len();
        frame(
            &ctx,
            &mut studio,
            vec![key(Key::V, Modifiers::CTRL), Event::Paste(payload.clone())],
        );
        assert_eq!(
            studio.history.len(),
            history + 1,
            "one native paste creates one undo step"
        );
        assert_eq!(count(&studio), 2);
        assert_ne!(studio.selection[0].1, first);
        frame(
            &ctx,
            &mut studio,
            vec![key(Key::X, Modifiers::CTRL), Event::Cut],
        );
        assert_eq!(count(&studio), 1);
        frame(
            &ctx,
            &mut studio,
            vec![
                key(Key::Z, Modifiers::CTRL),
                Event::ModifiersChanged(Modifiers::NONE),
            ],
        );
        assert_eq!(
            count(&studio),
            2,
            "fast Ctrl release must still undo the cut"
        );
        frame(
            &ctx,
            &mut studio,
            vec![key(Key::Z, Modifiers::CTRL | Modifiers::SHIFT)],
        );
        assert_eq!(count(&studio), 1);
        frame(&ctx, &mut studio, vec![key(Key::Z, Modifiers::CTRL)]);
        frame(&ctx, &mut studio, vec![key(Key::Y, Modifiers::CTRL)]);
        assert_eq!(count(&studio), 1);
        let mut other_window = Studio::new();
        frame(&context(), &mut other_window, vec![Event::Paste(payload)]);
        assert_eq!(
            count(&other_window),
            1,
            "OS clipboard works without an internal clipboard"
        );
    }

    #[test]
    fn photo_adjustment_chords_fire_on_press_and_save_the_selected_set() {
        use crate::photo::{PhotoImage, edits};
        let ctx = context();
        // This test renders the complete Photo workspace, including its icon toolbar.
        crate::ui::theme::apply(&ctx);
        let mut studio = Studio::new();
        studio.persona = Persona::Photo;
        studio.show_welcome = false;
        let folder = std::env::temp_dir().join(format!(
            "omadesign-photo-shortcuts-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&folder).unwrap();
        let paths: Vec<_> = (0..3)
            .map(|i| folder.join(format!("photo-{i}.png")))
            .collect();
        for path in &paths {
            image::RgbaImage::from_pixel(4, 4, image::Rgba([100, 80, 60, 255]))
                .save(path)
                .unwrap();
            studio.photo.images.push(PhotoImage::load(path).unwrap());
        }
        studio.photo.select_image(0);
        studio.photo.images[0].develop.exposure = 0.6;
        let shift = Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT;
        let output = frame(
            &ctx,
            &mut studio,
            vec![
                key(Key::C, shift),
                Event::Copy,
                Event::ModifiersChanged(Modifiers::NONE),
            ],
        );
        assert!(
            output.is_empty(),
            "adjustment copy must not replace the system clipboard"
        );
        let copied = studio.photo.copied_adjustments.clone().unwrap();
        assert_eq!(copied.params.exposure, 0.6);
        assert!(!copied.categories.crop && !copied.categories.rotation);
        studio.photo.images[0].develop.exposure = 0.9;
        frame(
            &ctx,
            &mut studio,
            vec![
                key(Key::A, Modifiers::CTRL),
                Event::ModifiersChanged(Modifiers::NONE),
            ],
        );
        assert_eq!(studio.photo.selected_count(), 3);
        assert_eq!(
            studio.photo.selected,
            Some(0),
            "select all preserves the active source"
        );
        // No Paste event: this is exactly what the patched native bridge emits
        // when the OS clipboard is empty. Opening the dialog cannot modify photos.
        frame(
            &ctx,
            &mut studio,
            vec![key(Key::V, shift), Event::ModifiersChanged(Modifiers::NONE)],
        );
        fn contains_text(shape: &egui::Shape, text: &str) -> bool {
            match shape {
                egui::Shape::Text(text_shape) => text_shape.galley.text().contains(text),
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| contains_text(shape, text)),
                _ => false,
            }
        }
        let mut dialog_visible = false;
        // Egui's first modal pass measures the content before painting it.
        for _ in 0..3 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200., 800.),
                    )),
                    ..Default::default()
                },
                |ui| crate::ui::photo::show(ui, &mut studio),
            );
            output.textures_delta.clear();
            dialog_visible |= output
                .shapes
                .iter()
                .any(|shape| contains_text(&shape.shape, "Apply adjustments"));
        }
        assert!(
            dialog_visible,
            "empty OS clipboard still opens the category dialog on key press"
        );
        assert_eq!(studio.photo.images[1].develop.exposure, 0.0);
        assert_eq!(
            studio
                .photo
                .copied_adjustments
                .as_ref()
                .unwrap()
                .params
                .exposure,
            0.6,
            "copied adjustments are an immutable snapshot"
        );
        // Dismiss the modal before exercising the save chord independently.
        let save_ctx = context();
        studio.photo.select_with(1, false, false);
        studio.photo.select_with(2, true, false);
        studio.photo.images[1].develop.exposure = 0.4;
        studio.photo.images[2].develop.exposure = 0.8;
        frame(
            &save_ctx,
            &mut studio,
            vec![
                key(Key::S, Modifiers::CTRL),
                Event::ModifiersChanged(Modifiers::NONE),
            ],
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while studio.photo.is_saving() && std::time::Instant::now() < deadline {
            studio.photo.poll(&save_ctx);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(!studio.photo.is_saving());
        assert!(
            studio.photo.save_error().is_empty(),
            "{}",
            studio.photo.save_error()
        );
        assert!(
            !edits::sidecar_path(&paths[0]).exists(),
            "unselected source stays unsaved"
        );
        for (index, expected) in [(1, 0.4), (2, 0.8)] {
            assert_eq!(
                edits::load(
                    &paths[index],
                    &edits::SourceIdentity::read(&paths[index]).unwrap()
                )
                .unwrap()
                .unwrap()
                .exposure,
                expected
            );
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn photo_shortcuts_cannot_edit_hidden_design_artwork() {
        let ctx = context();
        let mut studio = Studio::new();
        let id = add_rectangle(&mut studio, 25.0);
        let shape = studio.doc.find_shape(1, id).unwrap().clone();
        let history = studio.history.len();
        let style = studio.style.clone();
        let payload = copied(frame(&ctx, &mut studio, vec![Event::Copy]));
        studio.persona = Persona::Photo;
        studio.tool = Tool::Hand;
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        for key_code in [
            Key::C,
            Key::X,
            Key::V,
            Key::D,
            Key::G,
            Key::Num8,
            Key::T,
            Key::OpenBracket,
            Key::CloseBracket,
            Key::Semicolon,
        ] {
            for modifiers in [ctrl, ctrl | Modifiers::SHIFT, ctrl | Modifiers::ALT] {
                // Adjustment paste is separately tested; there is no copied look here.
                frame(
                    &ctx,
                    &mut studio,
                    vec![
                        key(key_code, modifiers),
                        Event::ModifiersChanged(Modifiers::NONE),
                    ],
                );
            }
        }
        frame(
            &ctx,
            &mut studio,
            vec![Event::Cut, Event::Paste(payload), Event::Copy],
        );
        for key_code in [
            Key::Delete,
            Key::Backspace,
            Key::ArrowLeft,
            Key::ArrowRight,
            Key::ArrowUp,
            Key::ArrowDown,
            Key::X,
            Key::D,
            Key::OpenBracket,
            Key::CloseBracket,
        ] {
            for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
                frame(&ctx, &mut studio, vec![key(key_code, modifiers)]);
            }
        }
        assert_eq!(studio.doc.find_shape(1, id), Some(&shape));
        assert_eq!(count(&studio), 1);
        assert_eq!(studio.selection, vec![(1, id)]);
        assert_eq!(studio.history.len(), history);
        assert_eq!(studio.style, style);
        assert_eq!(studio.tool, Tool::Hand);
        let hints = studio.key_hints(&ctx);
        assert!(!hints.keys.iter().any(|hint| matches!(
            hint.label,
            "Copy"
                | "Cut"
                | "Paste"
                | "Duplicate"
                | "Free transform"
                | "Group objects"
                | "Compound shape"
        )));
    }

    #[test]
    fn retained_native_clipboard_keys_leave_focused_text_fields_in_charge() {
        let ctx = context();
        let mut studio = Studio::new();
        studio.persona = Persona::Photo;
        studio.show_welcome = false;
        let mut value = "Before".to_owned();
        let command = Modifiers::CTRL | Modifiers::COMMAND;
        for (index, events) in [
            vec![],
            vec![key(Key::A, command)],
            vec![
                key(Key::V, command | Modifiers::SHIFT),
                Event::Paste("After".into()),
                Event::ModifiersChanged(Modifiers::NONE),
            ],
        ]
        .into_iter()
        .enumerate()
        {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    studio.handle_shortcuts(ui.ctx());
                    let response = ui.text_edit_singleline(&mut value);
                    if index == 0 {
                        response.request_focus();
                    }
                },
            );
            output.textures_delta.clear();
        }
        assert_eq!(value, "After", "native text paste is applied exactly once");
        assert!(studio.photo.copied_adjustments.is_none());
        assert!(!studio.photo.status.contains("Copy adjustments"));
    }

    #[test]
    fn style_clipboard_replays_modifier_changes_within_and_between_frames() {
        let ctx = context();
        let mut studio = Studio::new();
        let source = add_rectangle(&mut studio, 10.0);
        studio.doc.find_shape_mut(1, source).unwrap().style.fill = Fill::None;
        let mods = Modifiers::CTRL | Modifiers::ALT;
        let payload = copied(frame(
            &ctx,
            &mut studio,
            vec![
                Event::ModifiersChanged(mods),
                Event::Copy,
                Event::ModifiersChanged(Modifiers::NONE),
            ],
        ));
        assert!(payload.starts_with("omadesign-style:"));
        assert!(
            studio.clipboard.is_empty(),
            "style copy must not copy objects"
        );
        let dest = add_rectangle(&mut studio, 60.0);
        studio.style_clip = None;
        frame(&ctx, &mut studio, vec![Event::ModifiersChanged(mods)]);
        frame(
            &ctx,
            &mut studio,
            vec![
                Event::Paste(payload),
                Event::ModifiersChanged(Modifiers::NONE),
            ],
        );
        assert_eq!(count(&studio), 2);
        assert_eq!(
            studio.doc.find_shape(1, dest).unwrap().style.fill,
            Fill::None
        );
        frame(&ctx, &mut studio, vec![key(Key::Z, Modifiers::CTRL)]);
        assert_eq!(
            studio.doc.find_shape(1, dest).unwrap().style,
            Style::default()
        );
    }

    #[test]
    fn select_duplicate_arrange_combine_and_nudge_use_native_chords() {
        let ctx = context();
        let mut studio = Studio::new();
        studio.doc.layers[0] = Layer::raster("Background", 1280, 800).unwrap();
        let a = add_rectangle(&mut studio, 10.0);
        let b = add_rectangle(&mut studio, 50.0);
        let c = add_rectangle(&mut studio, 90.0);
        studio.selection = vec![(1, a)];
        let order = |s: &Studio| {
            s.doc.layers[1]
                .kind
                .shapes()
                .unwrap()
                .iter()
                .map(|s| s.id)
                .collect::<Vec<_>>()
        };
        frame(
            &ctx,
            &mut studio,
            vec![key(Key::CloseBracket, Modifiers::CTRL)],
        );
        assert_eq!(order(&studio), vec![b, a, c]);
        frame(
            &ctx,
            &mut studio,
            vec![key(
                Key::CloseCurlyBracket,
                Modifiers::CTRL | Modifiers::SHIFT,
            )],
        );
        assert_eq!(order(&studio), vec![b, c, a]);
        frame(
            &ctx,
            &mut studio,
            vec![key(Key::OpenBracket, Modifiers::CTRL)],
        );
        assert_eq!(order(&studio), vec![b, a, c]);
        frame(
            &ctx,
            &mut studio,
            vec![key(
                Key::OpenCurlyBracket,
                Modifiers::CTRL | Modifiers::SHIFT,
            )],
        );
        assert_eq!(order(&studio), vec![a, b, c]);
        frame(
            &ctx,
            &mut studio,
            vec![
                key(Key::ArrowLeft, Modifiers::SHIFT),
                key(Key::ArrowUp, Modifiers::SHIFT),
                key(Key::ArrowRight, Modifiers::NONE),
                key(Key::ArrowDown, Modifiers::NONE),
            ],
        );
        let Geom::Rect { origin, .. } = studio.doc.find_shape(1, a).unwrap().geom else {
            panic!("rectangle");
        };
        assert_eq!(origin, Pt::new(1.0, 11.0));
        frame(&ctx, &mut studio, vec![key(Key::D, Modifiers::CTRL)]);
        assert_eq!(count(&studio), 4);
        frame(&ctx, &mut studio, vec![key(Key::Delete, Modifiers::NONE)]);
        assert_eq!(count(&studio), 3);
        studio.doc.find_shape_mut(1, c).unwrap().locked = true;
        frame(&ctx, &mut studio, vec![key(Key::A, Modifiers::CTRL)]);
        assert_eq!(studio.selection, vec![(1, a), (1, b)]);
        let source_a = studio.doc.find_shape(1, a).unwrap().clone();
        frame(&ctx, &mut studio, vec![key(Key::G, Modifiers::CTRL)]);
        let group = studio.selected_layer.unwrap();
        assert!(
            studio
                .doc
                .layers
                .iter()
                .any(|l| l.id == group && l.is_group)
        );
        assert_eq!(
            studio.doc.layers.iter().filter_map(|l| l.find(a)).next(),
            Some(&source_a)
        );
        assert_eq!(
            studio
                .doc
                .layers
                .iter()
                .filter_map(|l| l.kind.shapes())
                .map(|s| s.len())
                .sum::<usize>(),
            3
        );
        frame(
            &ctx,
            &mut studio,
            vec![key(Key::G, Modifiers::CTRL | Modifiers::SHIFT)],
        );
        assert!(!studio.doc.layers.iter().any(|l| l.id == group));
        studio.undo();
        studio.undo();
        assert_eq!(count(&studio), 3);
        studio.selection = vec![(1, a), (1, b)];
        frame(&ctx, &mut studio, vec![key(Key::Num8, Modifiers::CTRL)]);
        assert_eq!(count(&studio), 2);
        frame(
            &ctx,
            &mut studio,
            vec![key(Key::Num8, Modifiers::CTRL | Modifiers::SHIFT)],
        );
        assert_eq!(count(&studio), 3);
        studio.doc.layers[1].visible = false;
        frame(&ctx, &mut studio, vec![key(Key::A, Modifiers::CTRL)]);
        assert!(studio.selection.is_empty());
        studio.doc.layers[1].visible = true;
        studio.doc.layers[1].locked = true;
        frame(&ctx, &mut studio, vec![key(Key::A, Modifiers::CTRL)]);
        assert!(studio.selection.is_empty());
    }

    #[test]
    fn type_editor_uses_native_clipboard_and_per_event_shift_selection() {
        let ctx = context();
        let mut studio = Studio::new();
        studio.show_welcome = false;
        studio.place_text(Pt::new(40.0, 80.0));
        frame(&ctx, &mut studio, vec![Event::Text("héllo".into())]);
        frame(
            &ctx,
            &mut studio,
            vec![
                key(Key::Home, Modifiers::NONE),
                key(Key::ArrowRight, Modifiers::SHIFT),
                key(Key::ArrowRight, Modifiers::SHIFT),
            ],
        );
        assert_eq!(copied(frame(&ctx, &mut studio, vec![Event::Copy])), "hé");
        assert_eq!(copied(frame(&ctx, &mut studio, vec![Event::Cut])), "hé");
        assert_eq!(studio.live_type_mut().unwrap().content, "llo");
        frame(
            &ctx,
            &mut studio,
            vec![
                key(Key::A, Modifiers::CTRL),
                Event::Paste("Bonjour\nworld".into()),
            ],
        );
        assert_eq!(studio.live_type_mut().unwrap().content, "Bonjour\nworld");
        frame(&ctx, &mut studio, vec![key(Key::Home, Modifiers::SHIFT)]);
        assert_eq!(copied(frame(&ctx, &mut studio, vec![Event::Copy])), "world");
        frame(&ctx, &mut studio, vec![key(Key::D, Modifiers::CTRL)]);
        assert_eq!(
            count(&studio),
            1,
            "object commands must not affect live text"
        );
        frame(&ctx, &mut studio, vec![key(Key::Z, Modifiers::CTRL)]);
        assert!(studio.type_edit.is_none());
        frame(
            &ctx,
            &mut studio,
            vec![key(Key::Z, Modifiers::CTRL | Modifiers::SHIFT)],
        );
        let Geom::Text(run) = &studio.doc.layers[1].kind.shapes().unwrap()[0].geom else {
            panic!("text");
        };
        assert_eq!(run.content, "Bonjour\nworld");
    }

    #[test]
    fn history_paste_edits_active_type_once_and_preserves_inspector_focus() {
        let ctx = context();
        let mut studio = Studio::new();
        studio.show_welcome = false;
        studio.place_text(Pt::new(40.0, 80.0));
        frame(
            &ctx,
            &mut studio,
            vec![
                key(Key::Insert, Modifiers::ALT | Modifiers::SHIFT),
                Event::Paste("History text".into()),
            ],
        );
        assert_eq!(studio.live_type_mut().unwrap().content, "History text");
        assert_eq!(count(&studio), 1);
        assert!(studio.clipboard_jobs.is_empty());
        studio.commit_type_edit();

        let field = egui::Id::new("history-paste-inspector");
        let mut value = String::new();
        let mut run = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    studio.handle_shortcuts(ui.ctx());
                    ui.add(egui::TextEdit::singleline(&mut value).id(field))
                        .request_focus();
                },
            );
            output.textures_delta.clear();
        };
        run(vec![]);
        run(vec![
            key(Key::Insert, Modifiers::ALT | Modifiers::SHIFT),
            Event::Paste("Field history".into()),
        ]);
        assert_eq!(value, "Field history");
        assert_eq!(count(&studio), 1);
        assert!(studio.clipboard_jobs.is_empty());
    }

    #[test]
    fn focused_inspector_keeps_its_own_editing_shortcuts() {
        let ctx = context();
        let mut studio = Studio::new();
        let selected = add_rectangle(&mut studio, 10.0);
        let mut value = "Inspector value".to_owned();
        let mut run = |events, focus| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    studio.handle_shortcuts(ui.ctx());
                    let response = ui.text_edit_singleline(&mut value);
                    if focus {
                        response.request_focus();
                    }
                },
            );
            output.textures_delta.clear();
            output.platform_output.commands
        };
        run(vec![], true);
        run(
            vec![key(Key::A, Modifiers::CTRL | Modifiers::COMMAND)],
            false,
        );
        assert_eq!(copied(run(vec![Event::Copy], false)), "Inspector value");
        assert_eq!(copied(run(vec![Event::Cut], false)), "Inspector value");
        run(
            vec![
                Event::Paste("32".into()),
                key(Key::D, Modifiers::CTRL | Modifiers::COMMAND),
            ],
            false,
        );
        run(
            vec![key(Key::Z, Modifiers::CTRL | Modifiers::COMMAND)],
            false,
        );
        run(
            vec![key(
                Key::Z,
                Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT,
            )],
            false,
        );
        assert_eq!(count(&studio), 1);
        assert_eq!(studio.selection, vec![(1, selected)]);
        assert!(studio.clipboard.is_empty());
    }

    #[test]
    fn modal_and_popup_shortcuts_never_leak_to_the_document() {
        let ctx = context();
        let mut studio = Studio::new();
        add_rectangle(&mut studio, 10.0);
        let events = || {
            vec![
                Event::Cut,
                key(Key::D, Modifiers::CTRL),
                key(Key::N, Modifiers::CTRL),
                key(Key::F1, Modifiers::NONE),
            ]
        };
        studio.pending_nav = Some(PendingNav::CloseTab(0));
        frame(&ctx, &mut studio, events());
        assert_eq!(count(&studio), 1);
        assert_eq!(studio.tab_count(), 1);
        assert!(!studio.show_shortcuts);
        studio.pending_nav = None;
        egui::Popup::open_id(&ctx, egui::Id::new("test-popup"));
        frame(&ctx, &mut studio, events());
        assert_eq!(count(&studio), 1);
        assert!(!studio.show_shortcuts);
        egui::Popup::close_id(&ctx, egui::Id::new("test-popup"));
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.ctx().memory_mut(|memory| {
                memory.set_modal_layer(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new("test-modal"),
                ))
            });
        });
        output.textures_delta.clear();
        frame(&ctx, &mut studio, events());
        assert_eq!(count(&studio), 1);
        assert_eq!(studio.tab_count(), 1);
        assert!(!studio.show_shortcuts);
    }

    #[test]
    fn zoom_new_help_and_shift_tool_chords_change_the_correct_state() {
        let ctx = context();
        let mut studio = Studio::new();
        studio.show_welcome = false;
        studio.view.scale = 1.0;
        frame(&ctx, &mut studio, vec![key(Key::Equals, Modifiers::CTRL)]);
        assert_eq!(studio.view.scale, 1.25);
        frame(&ctx, &mut studio, vec![key(Key::Minus, Modifiers::CTRL)]);
        assert_eq!(studio.view.scale, 1.0);
        studio.view.scale = 4.0;
        frame(&ctx, &mut studio, vec![key(Key::Num1, Modifiers::CTRL)]);
        assert_eq!(studio.view.scale, 1.0);
        studio.need_fit = false;
        frame(&ctx, &mut studio, vec![key(Key::Num0, Modifiers::CTRL)]);
        assert!(studio.need_fit);
        frame(&ctx, &mut studio, vec![key(Key::O, Modifiers::SHIFT)]);
        assert_eq!(studio.tool, Tool::Artboard);
        studio.persona = Persona::Pixel;
        frame(&ctx, &mut studio, vec![key(Key::M, Modifiers::SHIFT)]);
        assert_eq!(studio.tool, Tool::Marquee);
        frame(&ctx, &mut studio, vec![key(Key::O, Modifiers::SHIFT)]);
        assert_eq!(studio.tool, Tool::EllipseMarquee);
        studio.brush.hardness = 0.5;
        let size = studio.brush.size;
        frame(
            &ctx,
            &mut studio,
            vec![key(Key::CloseCurlyBracket, Modifiers::SHIFT)],
        );
        assert!((studio.brush.hardness - 0.58).abs() < 1e-5);
        assert_eq!(studio.brush.size, size);
        frame(
            &ctx,
            &mut studio,
            vec![key(Key::OpenCurlyBracket, Modifiers::SHIFT)],
        );
        assert!((studio.brush.hardness - 0.5).abs() < 1e-5);
        frame(
            &ctx,
            &mut studio,
            vec![
                key(Key::CloseBracket, Modifiers::NONE),
                key(Key::OpenBracket, Modifiers::NONE),
            ],
        );
        assert_eq!(studio.brush.size, size);
        studio.persona = Persona::Photo;
        frame(&ctx, &mut studio, vec![key(Key::Equals, Modifiers::CTRL)]);
        assert_eq!(studio.photo.view_scale, 1.25);
        frame(&ctx, &mut studio, vec![key(Key::Minus, Modifiers::CTRL)]);
        assert_eq!(studio.photo.view_scale, 1.0);
        studio.photo.fit_scale = 0.25;
        studio.photo.view_offset = egui::vec2(30.0, 20.0);
        frame(&ctx, &mut studio, vec![key(Key::Num1, Modifiers::CTRL)]);
        assert_eq!(studio.photo.view_scale, 4.0);
        assert_eq!(studio.photo.view_offset, egui::Vec2::ZERO);
        studio.photo.view_scale = 3.0;
        frame(&ctx, &mut studio, vec![key(Key::Num0, Modifiers::CTRL)]);
        assert_eq!(studio.photo.view_scale, 1.0);
        frame(&ctx, &mut studio, vec![key(Key::F1, Modifiers::NONE)]);
        assert!(studio.show_shortcuts);
        frame(&ctx, &mut studio, vec![key(Key::N, Modifiers::CTRL)]);
        assert_eq!(studio.tab_count(), 2);
    }

    #[test]
    fn every_advertised_tool_and_motion_transport_key_works() {
        let ctx = context();
        let mut studio = Studio::new();
        studio.show_welcome = false;
        for (persona, tools) in [
            (Persona::Design, Tool::design_well()),
            (Persona::Pixel, Tool::pixel_well()),
            (Persona::Photo, Tool::photo_well()),
            (Persona::Motion, Tool::motion_well()),
            (Persona::Layout, Tool::layout_well()),
        ] {
            studio.persona = persona;
            for &tool in tools {
                studio.tool = if tool == Tool::Hand {
                    Tool::Zoom
                } else {
                    Tool::Hand
                };
                let (name, mods) = tool
                    .key()
                    .strip_prefix("Shift+")
                    .map_or((tool.key(), Modifiers::NONE), |name| {
                        (name, Modifiers::SHIFT)
                    });
                let pressed = Key::from_name(name).expect("advertised egui key");
                frame(&ctx, &mut studio, vec![key(pressed, mods)]);
                assert_eq!(studio.tool, tool, "{persona:?}: {}", tool.key());
            }
        }
        studio.persona = Persona::Motion;
        let id = add_rectangle(&mut studio, 10.0);
        studio.playhead = 0.5;
        frame(&ctx, &mut studio, vec![key(Key::K, Modifiers::NONE)]);
        assert!(
            studio
                .doc
                .motion
                .tracks
                .iter()
                .any(|track| track.shape == id)
        );
        frame(&ctx, &mut studio, vec![key(Key::Space, Modifiers::NONE)]);
        assert!(studio.playing);
        frame(&ctx, &mut studio, vec![key(Key::Space, Modifiers::NONE)]);
        assert!(!studio.playing);
        frame(&ctx, &mut studio, vec![key(Key::End, Modifiers::NONE)]);
        assert_eq!(studio.playhead, studio.doc.motion.duration);
        frame(&ctx, &mut studio, vec![key(Key::Home, Modifiers::NONE)]);
        assert_eq!(studio.playhead, 0.0);
    }

    fn key_repeat(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: true,
            modifiers,
        }
    }

    #[test]
    fn motion_delete_strips_animation_and_ignores_a_held_key() {
        let ctx = context();
        let mut studio = Studio::new();
        studio.persona = Persona::Motion;
        let id = add_rectangle(&mut studio, 10.0);
        studio
            .doc
            .motion
            .set_key(id, Prop::X, 0.0, 0.0, Ease::Linear);
        studio
            .doc
            .motion
            .set_key(id, Prop::X, 1.0, 24.0, Ease::Linear);
        frame(&ctx, &mut studio, vec![key(Key::Delete, Modifiers::NONE)]);
        assert_eq!(count(&studio), 1);
        assert!(!studio.doc.motion.has_shape(id));
        frame(
            &ctx,
            &mut studio,
            vec![key_repeat(Key::Delete, Modifiers::NONE)],
        );
        assert_eq!(count(&studio), 1);
        assert!(studio.doc.find_shape(1, id).is_some());
        frame(
            &ctx,
            &mut studio,
            vec![Event::Key {
                key: Key::Delete,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        frame(&ctx, &mut studio, vec![key(Key::Delete, Modifiers::NONE)]);
        assert_eq!(count(&studio), 0);
    }

    #[test]
    fn motion_delete_of_a_selected_key_does_not_take_the_object() {
        let ctx = context();
        let mut studio = Studio::new();
        studio.persona = Persona::Motion;
        let id = add_rectangle(&mut studio, 10.0);
        studio
            .doc
            .motion
            .set_key(id, Prop::Scale, 0.0, 0.2, Ease::EaseOut);
        studio
            .doc
            .motion
            .set_key(id, Prop::Scale, 1.0, 1.0, Ease::Linear);
        studio.selected_key = Some((id, Prop::Scale, 1));
        frame(&ctx, &mut studio, vec![key(Key::Delete, Modifiers::NONE)]);
        assert_eq!(count(&studio), 1);
        assert!(studio.doc.motion.has_shape(id));
        assert_eq!(studio.selected_key, Some((id, Prop::Scale, 0)));
        frame(&ctx, &mut studio, vec![key(Key::Delete, Modifiers::NONE)]);
        assert_eq!(count(&studio), 1);
        assert!(!studio.doc.motion.has_shape(id));
    }
    #[test]
    fn pixel_control_d_deselects_and_super_d_duplicates_in_place() {
        let ctx = context();
        let mut s = Studio::new();
        s.persona = Persona::Pixel;
        let id = add_rectangle(&mut s, 20.);
        let before = s.doc.find_shape(1, id).unwrap().geom.clone();
        s.set_pixel_sel(Some(vec![255; (s.doc.width * s.doc.height) as usize]));
        frame(&ctx, &mut s, vec![key(Key::D, Modifiers::CTRL)]);
        assert!(s.pixel_sel.is_none());
        assert_eq!(count(&s), 1);
        let super_key = Modifiers {
            mac_cmd: true,
            command: true,
            ..Default::default()
        };
        frame(&ctx, &mut s, vec![key(Key::D, super_key)]);
        assert_eq!(count(&s), 2);
        let (li, id) = s.primary().unwrap();
        assert_eq!(s.doc.find_shape(li, id).unwrap().geom, before);
    }
}
