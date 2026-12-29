use clap::Parser;
use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use eventsource_stream::Eventsource;
use futures_util::{StreamExt, pin_mut};
use orquestrator_rust::local::{DaemonSession, LocalClient, open_url};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{io, path::PathBuf, time::Duration};
use tokio::{sync::mpsc, task::JoinHandle, time};

const ACCENT: Color = Color::Rgb(250, 178, 131);
const BACKGROUND: Color = Color::Rgb(10, 10, 10);
const PANEL: Color = Color::Rgb(30, 30, 30);
const MUTED: Color = Color::Rgb(128, 128, 128);
const LINK: &str = "https://auth.openai.com/codex/device";

#[derive(Parser)]
struct Args {
    #[arg(long)]
    demo: bool,
    #[arg(long)]
    port: Option<u16>,
    #[arg(long)]
    data: Option<PathBuf>,
}

#[derive(Clone, Deserialize)]
struct Session {
    id: String,
    title: String,
    last_run: Option<String>,
    last_state: Option<String>,
}

#[derive(Deserialize)]
struct Run {
    id: String,
    state: String,
    prompt: String,
    answer: String,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Settings {
    selected: Option<String>,
    models: Vec<Model>,
    demo: bool,
    api_mode: Option<bool>,
    connected: Option<bool>,
    diagnostic: Option<String>,
    link: Option<Device>,
    link_account: Option<usize>,
}

impl Settings {
    fn can_connect(&self) -> bool {
        !self.demo
            && self.api_mode == Some(false)
            && !self.link.as_ref().is_some_and(|link| {
                matches!(link.state.as_str(), "starting" | "waiting")
                    && self.link_account != Some(0)
            })
    }
}

#[derive(Deserialize)]
struct ModelSelection {
    selected: Option<String>,
}

#[derive(Deserialize)]
struct Model {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct Device {
    state: String,
    code: Option<String>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct Delta {
    seq: i64,
    kind: String,
    text: String,
}

enum Update {
    Event(String, Delta),
    Error(String, String),
}

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Commands,
    Sessions,
    Models,
    Connect,
    Device,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    New,
    Sessions,
    Models,
    Link,
    Cancel,
    Quit,
}

impl Command {
    const ENTRIES: [(Self, &'static str, &'static str, &'static str); 6] = [
        (Self::Link, "/connect", "Conexión y cuenta", ""),
        (Self::Models, "/models", "Cambiar modelo", "ctrl+t"),
        (Self::New, "/new", "Nueva sesión", "ctrl+n"),
        (Self::Sessions, "/sessions", "Abrir sesión", "ctrl+o"),
        (Self::Cancel, "", "Cancelar ejecución", "esc"),
        (Self::Quit, "", "Salir", "ctrl+c"),
    ];
}

enum PickerData {
    Models(Settings, Option<ModelSelection>),
    Connect(Settings),
}

struct Chat {
    client: LocalClient,
    current: Option<Session>,
    history: Vec<Run>,
    sessions: Vec<Session>,
    settings: Settings,
    chat_model: Option<String>,
    connection: Option<Settings>,
    picker: Option<JoinHandle<io::Result<PickerData>>>,
    models_ready: bool,
    menu_error: Option<String>,
    active: Option<String>,
    watcher: Option<JoinHandle<()>>,
    updates: mpsc::Sender<Update>,
    input: String,
    cursor: usize,
    notice: String,
    menu: Option<Menu>,
    filter: String,
    selection: usize,
    device: Option<Device>,
    scroll: u16,
}

impl Chat {
    fn new(client: LocalClient, settings: Settings, updates: mpsc::Sender<Update>) -> Self {
        Self {
            client,
            current: None,
            history: vec![],
            sessions: vec![],
            settings,
            chat_model: None,
            connection: None,
            picker: None,
            models_ready: false,
            menu_error: None,
            active: None,
            watcher: None,
            updates,
            input: String::new(),
            cursor: 0,
            notice: String::new(),
            menu: None,
            filter: String::new(),
            selection: 0,
            device: None,
            scroll: 0,
        }
    }

    fn set_menu(&mut self, menu: Option<Menu>) {
        if let Some(task) = self.picker.take() {
            task.abort();
        }
        self.menu = menu;
        self.models_ready = false;
        self.menu_error = None;
        self.selection = 0;
        self.filter.clear();
    }

    fn open_picker(&mut self, menu: Menu) {
        self.set_menu(Some(menu));
        self.connection = None;
        let client = self.client.clone();
        let path = self.session_model_path();
        self.picker = Some(tokio::spawn(async move {
            let settings = client.get("/settings").await?;
            if menu == Menu::Connect {
                return Ok(PickerData::Connect(settings));
            }
            let model = match path {
                Some(path) => Some(client.get(&path).await?),
                None => None,
            };
            Ok(PickerData::Models(settings, model))
        }));
    }

    fn finish_picker(&mut self, result: io::Result<PickerData>) {
        self.picker = None;
        match result {
            Ok(PickerData::Models(settings, model)) => {
                self.settings = settings;
                self.chat_model = model.and_then(|model| model.selected);
                self.models_ready = true;
            }
            Ok(PickerData::Connect(settings)) => self.connection = Some(settings),
            Err(error) => self.menu_error = Some(error.to_string()),
        }
    }

    fn session_model_path(&self) -> Option<String> {
        self.current
            .as_ref()
            .map(|session| format!("/sessions/{}/model", session.id))
    }

    fn effective_model(&self) -> Option<&str> {
        if self.settings.demo {
            Some("demo")
        } else {
            self.chat_model
                .as_deref()
                .or(self.settings.selected.as_deref())
        }
    }

    async fn load(&mut self, session: Session) -> io::Result<()> {
        let history: Vec<Run> = self
            .client
            .get(&format!("/sessions/{}/runs", session.id))
            .await?;
        let model: ModelSelection = self
            .client
            .get(&format!("/sessions/{}/model", session.id))
            .await?;
        self.reset();
        self.current = Some(session);
        self.chat_model = model.selected;
        self.set_history(history);
        Ok(())
    }

    fn set_history(&mut self, history: Vec<Run>) {
        self.history = history;
        if let Some(run) = self
            .history
            .last_mut()
            .filter(|turn| turn.state == "running")
        {
            run.answer.clear();
            let id = run.id.clone();
            self.watch(id);
        }
    }

    async fn refresh_history(&mut self) -> io::Result<()> {
        let Some(current) = &self.current else {
            return Ok(());
        };
        let sessions: Vec<Session> = self.client.get("/sessions").await?;
        let Some(session) = sessions.iter().find(|session| session.id == current.id) else {
            return Ok(());
        };
        let last = self.history.last();
        if session.last_state.as_deref() == Some("running")
            || last.map(|run| &run.id) != session.last_run.as_ref()
            || last.map(|run| &run.state) != session.last_state.as_ref()
        {
            let history = self
                .client
                .get(&format!("/sessions/{}/runs", current.id))
                .await?;
            self.set_history(history);
        }
        Ok(())
    }

    fn reset(&mut self) {
        if let Some(task) = self.watcher.take() {
            task.abort();
        }
        self.current = None;
        self.chat_model = None;
        self.history.clear();
        self.active = None;
        self.input.clear();
        self.cursor = 0;
        self.scroll = 0;
        self.notice.clear();
    }

    fn watch(&mut self, id: String) {
        if let Some(task) = self.watcher.take() {
            task.abort();
        }
        self.active = Some(id.clone());
        self.watcher = Some(tokio::spawn(watch(
            self.client.clone(),
            id,
            self.updates.clone(),
        )));
    }

    async fn submit(&mut self) -> io::Result<()> {
        let prompt = self.input.trim().to_owned();
        if prompt.is_empty() || self.active.is_some() {
            return Ok(());
        }
        if self.current.is_none() && self.effective_model().is_none() {
            return Err(io::Error::other(
                "Seleccione un modelo predeterminado con /models.",
            ));
        }
        if self.current.is_none() {
            let title: String = prompt.chars().take(48).collect();
            self.current = Some(
                self.client
                    .post("/sessions", json!({"title":title}))
                    .await?,
            );
        }
        let id = &self.current.as_ref().unwrap().id;
        let response: Value = self
            .client
            .post(&format!("/sessions/{id}/runs"), json!({"prompt":prompt}))
            .await?;
        let run = response["run"]
            .as_str()
            .ok_or_else(|| io::Error::other("No se recibió la ejecución."))?
            .to_owned();
        self.history.push(Run {
            id: run.clone(),
            state: "running".into(),
            prompt,
            answer: String::new(),
            error: None,
        });
        self.input.clear();
        self.cursor = 0;
        self.notice.clear();
        self.scroll = 0;
        self.watch(run);
        Ok(())
    }

    async fn action(&mut self, command: Command) -> io::Result<bool> {
        self.set_menu(None);
        match command {
            Command::New => self.reset(),
            Command::Sessions => {
                self.sessions = self.client.get("/sessions").await?;
                self.set_menu(Some(Menu::Sessions));
            }
            Command::Models => self.open_picker(Menu::Models),
            Command::Link => self.open_picker(Menu::Connect),
            Command::Cancel => {
                if let Some(id) = &self.active {
                    let _: Value = self
                        .client
                        .post(&format!("/runs/{id}/cancel"), json!({}))
                        .await?;
                    self.notice = "Cancelando…".into();
                }
            }
            Command::Quit => return Ok(true),
        }
        Ok(false)
    }

    fn matches(&self, text: &str) -> bool {
        text.to_lowercase().contains(&self.filter.to_lowercase())
    }

    fn commands(
        &self,
    ) -> impl Iterator<Item = (Command, &'static str, &'static str, &'static str)> + '_ {
        let filter = self.filter.to_lowercase();
        Command::ENTRIES
            .into_iter()
            .filter(move |(_, slash, label, _)| {
                if filter.starts_with('/') {
                    slash.starts_with(&filter)
                } else {
                    slash.trim_start_matches('/').starts_with(&filter)
                        || label.to_lowercase().contains(&filter)
                }
            })
    }

    fn models(&self) -> impl Iterator<Item = &Model> {
        self.settings.models.iter().filter(|model| {
            self.models_ready
                && !self.settings.demo
                && self.settings.diagnostic.is_none()
                && (self.matches(&model.name) || self.matches(&model.id))
        })
    }

    fn entries(&self) -> Vec<(String, String)> {
        match self.menu {
            Some(Menu::Commands) => self
                .commands()
                .map(|(_, slash, label, key)| {
                    let name = if slash.is_empty() {
                        label.into()
                    } else {
                        format!("{slash}  {label}")
                    };
                    (name, key.into())
                })
                .collect(),
            Some(Menu::Sessions) => self
                .sessions
                .iter()
                .filter(|session| self.matches(&session.title))
                .map(|session| (session.title.clone(), String::new()))
                .collect(),
            Some(Menu::Models) => self
                .models()
                .map(|model| (model.name.clone(), model.id.clone()))
                .collect(),
            _ => vec![],
        }
    }

    async fn select(&mut self) -> io::Result<bool> {
        match self.menu {
            Some(Menu::Commands) => {
                let command = self.commands().nth(self.selection).map(|entry| entry.0);
                if let Some(command) = command {
                    return self.action(command).await;
                }
            }
            Some(Menu::Sessions) => {
                if let Some(session) = self
                    .sessions
                    .iter()
                    .filter(|s| self.matches(&s.title))
                    .nth(self.selection)
                    .cloned()
                {
                    self.load(session).await?;
                    self.set_menu(None);
                }
            }
            Some(Menu::Models) => {
                let model = self
                    .models()
                    .nth(self.selection)
                    .map(|model| model.id.clone());
                if let Some(model) = model {
                    let session = self.session_model_path();
                    let path = session.as_deref().unwrap_or("/model");
                    match self
                        .client
                        .post::<ModelSelection>(path, json!({"model":model}))
                        .await
                    {
                        Ok(result) => {
                            if session.is_some() {
                                self.chat_model = result.selected;
                            } else {
                                self.settings.selected = result.selected;
                            }
                            self.set_menu(None);
                        }
                        Err(error) => self.menu_error = Some(error.to_string()),
                    }
                }
            }
            Some(Menu::Device) if self.device.as_ref().is_some_and(|d| d.state == "waiting") => {
                open_url(LINK)?;
            }
            Some(Menu::Connect | Menu::Device) | None => {}
        }
        Ok(false)
    }

    fn insert(&mut self, text: &str) {
        let free = 12_000_usize.saturating_sub(self.input.len());
        let mut count = 0;
        for character in text.chars() {
            if count + character.len_utf8() > free {
                break;
            }
            count += character.len_utf8();
        }
        self.input.insert_str(self.cursor, &text[..count]);
        self.cursor += count;
    }

    fn previous(&self) -> usize {
        self.input[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    async fn key(&mut self, key: KeyEvent) -> io::Result<bool> {
        if key.kind == KeyEventKind::Release {
            return Ok(false);
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl {
            let command = match key.code {
                KeyCode::Char('c') => Some(Command::Quit),
                KeyCode::Char('n') => Some(Command::New),
                KeyCode::Char('o') => Some(Command::Sessions),
                KeyCode::Char('m' | 't') => Some(Command::Models),
                _ => None,
            };
            if let Some(command) = command {
                return self.action(command).await;
            }
            if key.code == KeyCode::Char('p') {
                self.set_menu(Some(Menu::Commands));
                return Ok(false);
            }
        }
        if self.menu.is_some() {
            match key.code {
                KeyCode::Esc => self.set_menu(None),
                KeyCode::Char('s' | 'S')
                    if self.menu == Some(Menu::Connect)
                        && (key.modifiers - KeyModifiers::SHIFT).is_empty()
                        && key.kind == KeyEventKind::Press =>
                {
                    if self.connection.as_ref().is_some_and(Settings::can_connect) {
                        match self.client.post("/codex/device", json!({})).await {
                            Ok(device) => {
                                self.device = Some(device);
                                self.set_menu(Some(Menu::Device));
                            }
                            Err(error) => self.menu_error = Some(error.to_string()),
                        }
                    }
                }
                KeyCode::Up => self.selection = self.selection.saturating_sub(1),
                KeyCode::Down => {
                    self.selection =
                        (self.selection + 1).min(self.entries().len().saturating_sub(1))
                }
                KeyCode::Enter => return self.select().await,
                KeyCode::Char(c)
                    if !ctrl && !matches!(self.menu, Some(Menu::Connect | Menu::Device)) =>
                {
                    self.filter.push(c);
                    self.selection = 0;
                }
                KeyCode::Backspace => {
                    if self.menu == Some(Menu::Commands) && self.filter == "/" {
                        self.set_menu(None);
                    } else {
                        self.filter.pop();
                        self.selection = 0;
                    }
                }
                _ => {}
            }
            return Ok(false);
        }
        match key.code {
            KeyCode::Esc => return self.action(Command::Cancel).await,
            KeyCode::Char('/') if self.input.is_empty() && !ctrl => {
                self.set_menu(Some(Menu::Commands));
                self.filter.push('/');
            }
            KeyCode::Char(c) if !ctrl => self.insert(c.encode_utf8(&mut [0; 4])),
            KeyCode::Backspace => {
                let previous = self.previous();
                self.input.drain(previous..self.cursor);
                self.cursor = previous;
            }
            KeyCode::Left => self.cursor = self.previous(),
            KeyCode::Right => {
                self.cursor += self.input[self.cursor..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8)
            }
            KeyCode::Home => {
                self.cursor = self.input[..self.cursor]
                    .rfind('\n')
                    .map_or(0, |index| index + 1)
            }
            KeyCode::End => {
                self.cursor = self.input[self.cursor..]
                    .find('\n')
                    .map_or(self.input.len(), |index| self.cursor + index)
            }
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::SHIFT) => self.insert("\n"),
            KeyCode::Enter => self.submit().await?,
            KeyCode::PageUp => self.scroll = self.scroll.saturating_add(8),
            KeyCode::PageDown => self.scroll = self.scroll.saturating_sub(8),
            _ => {}
        }
        Ok(false)
    }

    fn received(&mut self, update: Update) {
        match update {
            Update::Event(id, event) if self.active.as_deref() == Some(&id) => {
                let Some(run) = self.history.last_mut() else {
                    return;
                };
                match event.kind.as_str() {
                    "running" => {}
                    "delta" => run.answer.push_str(&event.text),
                    _ => {
                        if event.kind == "completed" {
                            run.answer = event.text;
                        } else {
                            run.error = Some(event.text);
                        }
                        run.state = event.kind;
                        self.active = None;
                        self.notice.clear();
                    }
                }
            }
            Update::Error(id, error) if self.active.as_deref() == Some(&id) => {
                self.active = None;
                self.notice = error;
            }
            _ => {}
        }
    }
}

async fn watch(client: LocalClient, id: String, updates: mpsc::Sender<Update>) {
    let mut cursor = 0;
    for _ in 0..4 {
        if let Ok(response) = client.events(&id, cursor).await {
            let stream = response.bytes_stream().eventsource();
            pin_mut!(stream);
            while let Some(Ok(event)) = stream.next().await {
                let Ok(event) = serde_json::from_str::<Delta>(&event.data) else {
                    continue;
                };
                cursor = event.seq;
                let done = !matches!(event.kind.as_str(), "running" | "delta");
                if updates
                    .send(Update::Event(id.clone(), event))
                    .await
                    .is_err()
                    || done
                {
                    return;
                }
            }
        }
        time::sleep(Duration::from_millis(550)).await;
    }
    let _ = updates
        .send(Update::Error(
            id,
            "La conexión se interrumpió. Reabrí la sesión para recuperar la respuesta.".into(),
        ))
        .await;
}

fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect()
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

fn render(frame: &mut Frame, app: &Chat) {
    let area = frame.area();
    frame.render_widget(
        Block::default().style(Style::default().bg(BACKGROUND)),
        area,
    );
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(2),
    ])
    .areas(area);
    let model = app.effective_model().unwrap_or("Elegí un modelo");
    frame.render_widget(
        Paragraph::new(if let Some(session) = &app.current {
            plain(&session.title)
        } else {
            String::new()
        })
        .style(Style::default().fg(MUTED)),
        header,
    );
    let input = if app.input.is_empty() {
        "Escribí un mensaje o pulsá / para ver los comandos".to_owned()
    } else {
        plain(&app.input)
    };
    let transcript: Vec<Line> = app
        .history
        .iter()
        .flat_map(|run| {
            let mut lines = vec![Line::styled(
                "│ Vos",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            )];
            lines.extend(
                plain(&run.prompt)
                    .lines()
                    .map(|line| Line::from(line.to_owned())),
            );
            lines.push(Line::default());
            let response = if run.answer.is_empty() && run.state == "running" {
                "Pensando…".to_owned()
            } else {
                plain(&run.answer)
            };
            lines.extend(response.lines().map(|line| Line::from(line.to_owned())));
            if let Some(error) = &run.error {
                lines.push(Line::styled(plain(error), Style::default().fg(ACCENT)));
            }
            lines.push(Line::default());
            lines
        })
        .collect();
    if app.current.is_none() {
        let focus = centered(body, 72, 8);
        if focus.height >= 5 {
            let [title, composer, keys] = Layout::vertical([
                Constraint::Length(2),
                Constraint::Min(0),
                Constraint::Length(2),
            ])
            .areas(focus);
            frame.render_widget(
                Paragraph::new("orquestrator")
                    .centered()
                    .style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
                title,
            );
            draw_prompt(frame, composer, &input, model, app);
            frame.render_widget(
                Paragraph::new("ctrl+o sesiones   ctrl+t modelos   ctrl+p comandos").fg(MUTED),
                keys,
            );
        }
    } else {
        let side = if body.width >= 104 {
            Constraint::Length(26)
        } else {
            Constraint::Length(0)
        };
        let [chat, context] =
            Layout::new(Direction::Horizontal, [Constraint::Min(0), side]).areas(body);
        let [messages, composer] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(5)]).areas(chat);
        let width = messages.width.max(1) as usize;
        let wrapped: usize = transcript
            .iter()
            .map(|line| line.width().max(1).div_ceil(width))
            .sum();
        let offset = wrapped
            .saturating_sub(messages.height as usize)
            .saturating_sub(app.scroll as usize)
            .min(u16::MAX as usize) as u16;
        frame.render_widget(
            Paragraph::new(transcript)
                .wrap(Wrap { trim: false })
                .scroll((offset, 0)),
            messages,
        );
        draw_prompt(frame, composer, &input, model, app);
        if context.width > 0 {
            let mut sidebar = vec![
                Line::styled("Contexto", Style::default().add_modifier(Modifier::BOLD)),
                Line::from(""),
                Line::from(plain(model)),
                Line::from(format!("{} mensajes", app.history.len() * 2)),
                Line::from(""),
            ];
            if app.active.is_some() {
                sidebar.push(Line::styled("● En ejecución", Style::default().fg(ACCENT)));
            }
            frame.render_widget(
                Paragraph::new(sidebar).wrap(Wrap { trim: true }).block(
                    Block::default()
                        .style(Style::default().bg(PANEL))
                        .padding(ratatui::widgets::Padding::new(2, 1, 1, 1)),
                ),
                context,
            );
        }
    }
    frame.render_widget(
        Paragraph::new(vec![
            Line::styled(plain(&app.notice), Style::default().fg(ACCENT)),
            Line::styled(
                "  ctrl+p comandos   ctrl+n nueva sesión   esc cancelar",
                Style::default().fg(MUTED),
            ),
        ]),
        footer,
    );
    if let Some(menu) = app.menu {
        draw_menu(frame, app, menu);
    }
}

fn draw_prompt(frame: &mut Frame, area: Rect, input: &str, model: &str, app: &Chat) {
    if app.menu.is_none() && area.width > 6 && area.height > 1 {
        let room = (area.width - 5) as usize;
        let prefix = plain(&app.input[..app.cursor]);
        let mut lines = prefix.split('\n').peekable();
        let mut row = 0;
        while let Some(line) = lines.next() {
            let width = Line::raw(line).width();
            if lines.peek().is_none() {
                row += width / room;
                if row < (area.height - 1) as usize {
                    frame.set_cursor_position((
                        area.x + 3 + (width % room) as u16,
                        area.y + row as u16,
                    ));
                }
            } else {
                row += width.max(1).div_ceil(room);
            }
        }
    }
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(input.to_owned()),
            Line::from(""),
            Line::from(vec![
                Span::styled("Chat ", Style::default().fg(ACCENT)),
                Span::styled(plain(model), Style::default().fg(MUTED)),
            ]),
        ])
        .wrap(Wrap { trim: false })
        .block(
            Block::default()
                .borders(Borders::LEFT)
                .border_style(Style::default().fg(ACCENT))
                .style(Style::default().bg(PANEL))
                .padding(ratatui::widgets::Padding::horizontal(2)),
        ),
        area,
    );
}

fn draw_menu(frame: &mut Frame, app: &Chat, menu: Menu) {
    let area = centered(frame.area(), 68, 16);
    let title = match menu {
        Menu::Commands if app.filter.starts_with('/') => "Comandos /",
        Menu::Commands => "Comandos",
        Menu::Sessions => "Sesiones",
        Menu::Models if app.current.is_some() => "Modelos · Este chat",
        Menu::Models => "Modelos · Predeterminado para chats sin modelo propio",
        Menu::Connect => "Conexión",
        Menu::Device => "Vincular Codex",
    };
    frame.render_widget(Clear, area);
    let block = Block::bordered()
        .title(title)
        .border_style(Style::default().fg(MUTED))
        .style(Style::default().bg(PANEL));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if menu == Menu::Connect {
        frame.render_widget(
            Paragraph::new(connection_lines(app)).wrap(Wrap { trim: true }),
            inner,
        );
        return;
    }
    if menu == Menu::Device {
        let state = app.device.as_ref();
        let lines = match state.map(|device| device.state.as_str()) {
            Some("waiting") => vec![
                Line::from(plain(
                    state
                        .and_then(|device| device.code.as_deref())
                        .unwrap_or(""),
                ))
                .fg(ACCENT),
                Line::from(LINK),
                Line::from("Enter para abrir OpenAI."),
                Line::from("Esc para volver sin cancelar la vinculación."),
            ],
            Some("failed") => vec![Line::from(plain(
                state
                    .and_then(|device| device.message.as_deref())
                    .unwrap_or("Error de vinculación."),
            ))],
            _ => vec![
                Line::from("Solicitando el código de dispositivo…"),
                Line::from("Esc para volver sin cancelar la vinculación."),
            ],
        };
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), inner);
        return;
    }
    let (summary, controls) = if menu == Menu::Models {
        let summary = if app.models_ready {
            let label = match (&app.current, &app.chat_model) {
                (None, _) => "Predeterminado",
                (Some(_), Some(_)) => "Modelo efectivo (de este chat)",
                (Some(_), None) => "Modelo efectivo (hereda el predeterminado)",
            };
            format!(
                "{label}: {}",
                plain(app.effective_model().unwrap_or("ninguno"))
            )
        } else {
            String::new()
        };
        let controls = app
            .menu_error
            .as_ref()
            .filter(|_| app.models_ready)
            .map(|error| format!("No se guardó el modelo: {}", plain(error)))
            .unwrap_or_default();
        (summary, controls)
    } else {
        (String::new(), String::new())
    };
    let [summary_area, search, status, list, hint] = Layout::vertical([
        Constraint::Length(if summary.is_empty() { 0 } else { 2 }),
        Constraint::Length(1),
        Constraint::Length(if controls.is_empty() { 0 } else { 2 }),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(inner);
    frame.render_widget(
        Paragraph::new(summary).wrap(Wrap { trim: true }),
        summary_area,
    );
    frame.render_widget(
        Paragraph::new(controls)
            .fg(ACCENT)
            .wrap(Wrap { trim: true }),
        status,
    );
    let query = format!("Buscar: {}", plain(&app.filter));
    let width = search.width as usize;
    if width > 0 && search.height > 0 {
        let offset = Line::raw(&query).width().saturating_sub(width - 1);
        let column = Line::raw(&query).width() - offset;
        frame.render_widget(
            Paragraph::new(query).fg(ACCENT).scroll((0, offset as u16)),
            search,
        );
        frame.set_cursor_position((search.x + column as u16, search.y));
    }
    let entries: Vec<_> = app
        .entries()
        .into_iter()
        .map(|(name, key)| {
            ListItem::new(Line::from(vec![
                Span::raw(plain(&name)),
                Span::styled(format!("  {}", plain(&key)), Style::default().fg(MUTED)),
            ]))
        })
        .collect();
    if entries.is_empty() {
        let message = match menu {
            Menu::Models if app.picker.is_some() => "Cargando modelos…".into(),
            Menu::Models if !app.models_ready => format!(
                "No se pudieron cargar los modelos: {}",
                plain(app.menu_error.as_deref().unwrap_or("error desconocido"))
            ),
            Menu::Models if app.settings.demo => "La demo usa un modelo simulado fijo.".into(),
            Menu::Models if app.settings.diagnostic.is_some() => format!(
                "No se pudo cargar el catálogo: {}",
                plain(app.settings.diagnostic.as_deref().unwrap_or_default())
            ),
            Menu::Models if app.settings.models.is_empty() => "No hay modelos disponibles.".into(),
            Menu::Commands => "No hay comandos que coincidan.".into(),
            _ => "Sin resultados".into(),
        };
        frame.render_widget(Paragraph::new(message).wrap(Wrap { trim: true }), list);
    } else {
        let mut state =
            ListState::default().with_selected(Some(app.selection.min(entries.len() - 1)));
        frame.render_stateful_widget(
            List::new(entries)
                .highlight_style(Style::default().bg(Color::Rgb(55, 55, 55)))
                .highlight_symbol("› "),
            list,
            &mut state,
        );
    }
    frame.render_widget(
        Paragraph::new("↑ ↓ navegar     enter seleccionar     esc cerrar").fg(MUTED),
        hint,
    );
}

fn connection_lines(app: &Chat) -> Vec<Line<'static>> {
    let mut lines = vec![];
    if app.picker.is_some() {
        lines.push(Line::from("Consultando el modo de conexión…"));
    } else if let Some(settings) = &app.connection {
        if settings.demo {
            lines.push(Line::from("Modo demo · Sin proveedor ni cuenta real."));
        } else {
            match settings.api_mode {
                Some(true) => {
                    lines.push(Line::from("OpenAI · Clave de API"));
                    lines.push(Line::from(
                        "La vinculación por código no está disponible en este modo.",
                    ));
                }
                Some(false) => {
                    lines.push(Line::from("OpenAI · Cuenta principal de Codex"));
                    lines.push(Line::from(
                        match (settings.connected, &settings.diagnostic) {
                            (_, Some(_)) | (None, _) => {
                                "Estado de la cuenta: no se pudo verificar."
                            }
                            (Some(true), _) => "Estado de la cuenta: conectada.",
                            (Some(false), _) => "Estado de la cuenta: no conectada.",
                        },
                    ));
                    if settings.can_connect() {
                        let action = if settings.link.as_ref().is_some_and(|link| {
                            matches!(link.state.as_str(), "starting" | "waiting")
                        }) {
                            "S para confirmar y continuar la vinculación en curso."
                        } else {
                            "S para confirmar e iniciar la vinculación por código."
                        };
                        lines.push(Line::from(action).fg(ACCENT));
                    } else {
                        lines.push(Line::from("Otra cuenta tiene una vinculación en curso."));
                    }
                }
                None => lines.push(Line::from(
                    "OpenAI · No se pudo determinar el modo de cuenta.",
                )),
            }
        }
    }
    if let Some(error) = &app.menu_error {
        let context = if app.connection.is_some() {
            "No se pudo iniciar la vinculación"
        } else {
            "No se pudo consultar la conexión"
        };
        lines.push(Line::from(format!("{context}: {}", plain(error))));
    }
    lines.push(Line::from("Esc para volver."));
    lines
}

#[tokio::main]
async fn main() -> io::Result<()> {
    let args = Args::parse();
    let daemon = DaemonSession::open(
        args.demo,
        args.port.unwrap_or(if args.demo { 3301 } else { 3300 }),
        args.data,
    )
    .await?;
    let result = terminal(daemon.client.clone()).await;
    let closed = daemon.close().await;
    result.and(closed)
}

async fn terminal(client: LocalClient) -> io::Result<()> {
    let settings = client.get("/settings").await?;
    let (tx, mut rx) = mpsc::channel(128);
    let mut app = Chat::new(client, settings, tx);
    let mut events = EventStream::new();
    let mut tick = time::interval(Duration::from_secs(2));
    let mut terminal = ratatui::init();
    let result=async {
        loop {
            terminal.draw(|frame|render(frame,&app))?;
            tokio::select! {
                key=events.next()=>match key {
                    Some(Ok(Event::Key(key)))=>match app.key(key).await {
                        Ok(true)=>break, Ok(false)=>{},Err(error)=>app.notice=error.to_string()
                    },
                    Some(Ok(Event::Paste(content))) if app.menu.is_none()=>app.insert(&plain(&content)),
                    Some(Err(error))=>return Err(error),
                    None=>break,
                    _=>{},
                },
                update=rx.recv()=>{if let Some(update)=update{app.received(update);}},
                result=async { app.picker.as_mut().unwrap().await }, if app.picker.is_some()=>{
                    app.finish_picker(result.unwrap_or_else(|_| Err(io::Error::other("La consulta se interrumpió."))));
                },
                _=tick.tick(), if app.menu==Some(Menu::Device) || (app.menu.is_none() && app.current.is_some() && app.active.is_none())=>{
                    if app.menu == Some(Menu::Device) {
                        match app.client.get::<Device>("/codex/device").await {
                            Ok(device) if device.state=="authorized"=>{
                                app.notice="Cuenta autorizada. Elegí el modelo.".into();
                                if let Err(error)=app.action(Command::Models).await {app.notice=error.to_string();}
                            },
                            Ok(device)=>app.device=Some(device),
                            Err(error)=>app.notice=error.to_string(),
                        }
                    } else if let Err(error)=app.refresh_history().await {
                        app.notice=error.to_string();
                    }
                }
            }
        }
        Ok(())
    }.await;
    ratatui::restore();
    result
}

#[cfg(test)]
#[path = "orquestrator-tui/tests.rs"]
mod tests;
