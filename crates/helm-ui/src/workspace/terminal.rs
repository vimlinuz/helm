//! Project-local PTYs. Only the screen buffer and input queue live on the UI thread.
use super::*;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::{
    io::{Read, Write},
    path::PathBuf,
    thread,
};
use tokio::sync::mpsc;

enum Input {
    Bytes(Vec<u8>),
    Resize(PtySize),
}

fn shell(
    path: PathBuf,
    size: PtySize,
    mut input: mpsc::Receiver<Input>,
    output: mpsc::Sender<Vec<u8>>,
) -> Result<(), Box<dyn std::error::Error>> {
    if !path.is_dir() {
        return Err("Project directory unavailable".into());
    }
    let pair = native_pty_system().openpty(size)?;
    let mut command = std::env::var_os("HELM_SHELL")
        .map(CommandBuilder::new)
        .unwrap_or_else(CommandBuilder::new_default_prog);
    command.cwd(path);
    command.env("TERM", "xterm-256color");
    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    let mut child = pair.slave.spawn_command(command)?;
    drop(pair.slave);
    thread::spawn(move || {
        let mut buf = [0; 8192];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || output.blocking_send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    while let Some(event) = input.blocking_recv() {
        match event {
            Input::Bytes(bytes) => {
                if writer
                    .write_all(&bytes)
                    .and_then(|_| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
            Input::Resize(size) => {
                let _ = pair.master.resize(size);
            }
        }
    }
    drop(writer);
    drop(pair.master);
    if child.try_wait()?.is_none() {
        let _ = child.kill();
    }
    let _ = child.wait();
    Ok(())
}

pub(super) struct Terminal {
    focus: FocusHandle,
    screen: vt100::Parser,
    input: Option<mpsc::Sender<Input>>,
    error: Option<String>,
}

fn dimensions(w: &Window) -> PtySize {
    PtySize {
        rows: 12,
        cols: ((w.viewport_size().width / px(1.) - 32.) / 7.85).clamp(32., 500.) as u16,
        pixel_width: 0,
        pixel_height: 0,
    }
}

impl Terminal {
    pub(super) fn visible_text(&self) -> String {
        self.screen.screen().contents()
    }
    fn new(path: PathBuf, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let size = dimensions(w);
        let (tx, input) = mpsc::channel(256);
        let (output, mut rx) = mpsc::channel::<Vec<u8>>(32);
        let (exit, status) = tokio::sync::oneshot::channel();
        thread::spawn(move || {
            let result = shell(path, size, input, output)
                .err()
                .map(|e| e.to_string());
            let _ = exit.send(result);
        });
        cx.spawn(async move |this, cx| {
            while let Some(data) = rx.recv().await {
                if this
                    .update(cx, |this, cx| {
                        this.screen.process(&data);
                        for _ in 0..31 {
                            let Ok(more) = rx.try_recv() else {
                                break;
                            };
                            this.screen.process(&more);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.input = None;
                this.error = Some("Shell exited".into());
                cx.notify();
            });
            if let Ok(Some(message)) = status.await {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(message);
                    cx.notify();
                });
            }
        })
        .detach();
        Self {
            focus: cx.focus_handle(),
            screen: vt100::Parser::new(size.rows, size.cols, 3000),
            input: Some(tx),
            error: None,
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = &self.input else { return };
        let k = &event.keystroke;
        let key = k.key.as_str();
        if matches!(key, "pageup" | "pagedown") {
            let screen = self.screen.screen_mut();
            let offset = screen.scrollback();
            screen.set_scrollback(if key == "pageup" {
                offset + 10
            } else {
                offset.saturating_sub(10)
            });
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let bytes = if k.modifiers.control && k.modifiers.shift && key == "v" {
            let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
                return;
            };
            if text.contains(['\n', '\r', '\x1b']) || text.len() > 8192 {
                self.error = Some("Paste one line at a time (up to 8 KiB)".into());
                cx.notify();
                return;
            }
            text.into_bytes()
        } else if k.modifiers.control && key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic() {
            vec![key.as_bytes()[0] & 31]
        } else {
            match key {
                "enter" => "\r",
                "backspace" => "\x7f",
                "escape" => "\x1b",
                "tab" => "\t",
                "space" => " ",
                "left" => "\x1b[D",
                "right" => "\x1b[C",
                "up" => "\x1b[A",
                "down" => "\x1b[B",
                "home" => "\x1b[H",
                "end" => "\x1b[F",
                "delete" => "\x1b[3~",
                _ => match &k.key_char {
                    Some(text) => text,
                    None => return,
                },
            }
            .as_bytes()
            .to_vec()
        };
        self.screen.screen_mut().set_scrollback(0);
        self.error = input
            .try_send(Input::Bytes(bytes))
            .err()
            .map(|_| "Terminal input queue full".into());
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for Terminal {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = dimensions(w);
        if self.screen.screen().size() != (size.rows, size.cols)
            && let Some(tx) = &self.input
            && tx.try_send(Input::Resize(size)).is_ok()
        {
            self.screen.screen_mut().set_size(size.rows, size.cols);
        }
        let screen = self.screen.screen();
        let (row, col) = screen.cursor_position();
        let cursor = self.focus.is_focused(w)
            && !screen.hide_cursor()
            && screen.scrollback() == 0
            && self.input.is_some();
        let mut text = String::new();
        let mut highlights = Vec::new();
        for y in 0..size.rows {
            if y > 0 {
                text.push('\n');
            }
            for x in 0..size.cols {
                if let Some(cell) = screen.cell(y, x)
                    && !cell.is_wide_continuation()
                {
                    let start = text.len();
                    if cell.contents().is_empty() {
                        text.push(' ');
                    } else {
                        text.push_str(cell.contents());
                    }
                    let mut color = ansi(cell.fgcolor());
                    let mut background_color = ansi(cell.bgcolor());
                    if cell.inverse() {
                        color.get_or_insert(cx.theme().foreground);
                        background_color.get_or_insert(cx.theme().sidebar);
                        std::mem::swap(&mut color, &mut background_color);
                    }
                    if color.is_some() || background_color.is_some() || cell.bold() {
                        highlights.push((
                            start..text.len(),
                            HighlightStyle {
                                color,
                                background_color,
                                font_weight: cell.bold().then_some(FontWeight::BOLD),
                                ..Default::default()
                            },
                        ));
                    }
                }
            }
        }
        div()
            .id("pty")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| {
                    w.focus(&this.focus, cx);
                    cx.notify();
                }),
            )
            .relative()
            .overflow_hidden()
            .h(px(216.))
            .font_family(theme::CODE)
            .text_size(px(13.))
            .line_height(px(18.))
            .whitespace_nowrap()
            .child(StyledText::new(text).with_highlights(highlights))
            .when(cursor, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(col as f32 * 7.8))
                        .top(px(row as f32 * 18.))
                        .w(px(2.))
                        .h(px(17.))
                        .bg(cx.theme().primary),
                )
            })
    }
}

impl Workspace {
    pub(super) fn toggle_terminal(
        &mut self,
        _: &ToggleTerminal,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.nav.current().project() else {
            self.show(Panel::Project, w, cx);
            return;
        };
        let path = project.path.clone();
        self.terminal_open = !self.terminal_open;
        if self.terminal_open {
            let term = self
                .shells
                .entry(path.clone())
                .or_insert_with(|| cx.new(|cx| Terminal::new(path, w, cx)));
            w.focus(&term.read(cx).focus.clone(), cx);
        } else {
            w.focus(&self.focus, cx);
        }
        cx.notify();
    }
    pub(super) fn terminal_panel(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        if !self.terminal_open {
            return None;
        }
        let path = self.nav.current().project()?.path.clone();
        let Some(term) = self.shells.get(&path) else {
            self.terminal_open = false;
            return None;
        };
        let label = term
            .read(cx)
            .error
            .clone()
            .unwrap_or_else(|| format!("Terminal · {}", path.display()));
        Some(
            v_flex()
                .flex_shrink_0()
                .border_t_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().sidebar)
                .px(px(12.))
                .pb(px(6.))
                .child(
                    h_flex()
                        .h(px(34.))
                        .gap(px(6.))
                        .child(div().flex_1().truncate().child(label))
                        .child(
                            Button::new("end-shell")
                                .compact()
                                .ghost()
                                .label("End shell")
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.shells.remove(&path);
                                    this.terminal_open = false;
                                    w.focus(&this.focus, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            close_button("hide-shell", cx)
                                .tooltip("Hide terminal")
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.toggle_terminal(&ToggleTerminal, w, cx)
                                })),
                        ),
                )
                .child(term.clone()),
        )
    }
}

fn ansi(color: vt100::Color) -> Option<Hsla> {
    let hex = match color {
        vt100::Color::Default => return None,
        vt100::Color::Rgb(r, g, b) => u32::from_be_bytes([0, r, g, b]),
        vt100::Color::Idx(i @ 0..=15) => [
            0x24272b, 0xf07b79, 0x8bd498, 0xebce84, 0x86bafa, 0xd8a2ed, 0x70d4da, 0xced2d8,
            0x78818e, 0xff9898, 0x9dedad, 0xffdd87, 0x9dcfff, 0xefb5ff, 0x91edee, 0xffffff,
        ][i as usize],
        vt100::Color::Idx(i @ 16..=231) => {
            let i = i - 16;
            let value = |n: u8| [0, 95, 135, 175, 215, 255][n as usize];
            u32::from_be_bytes([0, value(i / 36), value(i / 6 % 6), value(i % 6)])
        }
        vt100::Color::Idx(i) => u32::from(8 + (i - 232) * 10) * 0x010101,
    };
    Some(rgb(hex).into())
}

#[cfg(test)]
mod tests {
    use super::{PathBuf, PtySize, ansi, mpsc, shell};
    #[test]
    fn terminal_palette_handles_all_indices() {
        assert_eq!(ansi(vt100::Color::Default), None);
        for i in 0..=255 {
            assert!(ansi(vt100::Color::Idx(i)).is_some());
        }
        assert_eq!(
            ansi(vt100::Color::Idx(196)),
            ansi(vt100::Color::Rgb(255, 0, 0))
        );
    }

    #[test]
    fn missing_directory_never_opens_the_home_shell() {
        let (_tx, input) = mpsc::channel(1);
        let (output, _rx) = mpsc::channel(1);
        let err = shell(
            PathBuf::from("/dev/null/not-a-directory"),
            PtySize::default(),
            input,
            output,
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "Project directory unavailable");
    }
}
