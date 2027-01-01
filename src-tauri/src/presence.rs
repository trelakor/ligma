//! Discord Rich Presence: shows the open file, where in it the user is
//! (the page, slide, chat, asset or webpage) and the selected tool, as
//! "Ligma". The tool's icon is the small image, blue while the window has
//! focus and grey while it doesn't. Discord names the activity after the Discord application, so
//! the application behind `CLIENT_ID` must be called "Ligma"
//!
//! Talking to Discord blocks, so a worker thread owns the connection. The
//! app sends it the wanted status every second and it forwards changes,
//! reconnecting whenever Discord is (re)started
//!
//! With invites on (`discordInvites`), the open file is also a Discord
//! party: one per file, sized by the people Figma shows in it. Friends can
//! then be invited from Discord's + menu, or ask to join from the user's
//! profile (Ligma asks the user first, unless `discordJoinRequests` is
//! off, which leaves requests to Discord). Joining starts Ligma through the
//! launch command `register_launch` leaves for Discord, and Discord hands
//! the party's secret, `<editor>/<file key>`, to `ACTIVITY_JOIN`. Ligma
//! opens that file, and Figma shows it to whoever has access
//!
//! Files hidden from their tab's menu (`HIDDEN_FILE`) show as "Designing a
//! file", without their name or where in them the user is. With
//! `discordHideFilesByDefault` every file is hidden instead, but those
//! shown from their tab's menu

use std::collections::BTreeSet;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use discord_rich_presence::activity::{Activity, Assets, Party, Secrets, Timestamps};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::discord_ipc::Ipc;

/// Application ID from the Discord Developer Portal. Empty: presence off
const CLIENT_ID: &str = "1563151879788167309";

const LOGO_URL: &str = "https://raw.githubusercontent.com/trelakor/ligma/main/assets/discord-logo.png";
/// The other app icons (Settings > App Icon) as the large image instead of
/// the logo, `<id>.png` here, rendered by `npm run discord-icons`
const APP_ICONS_URL: &str = "https://raw.githubusercontent.com/trelakor/ligma/main/assets/discord-icons";
/// Tool icons are art assets of the Discord application, uploaded in the
/// Developer Portal (Rich Presence > Art Assets) and named
/// `<product>-<focused|unfocused>-<slug>`. Only Figma Design's are there so
/// far. `npm run discord-assets` checks that every one is uploaded
const TOOLS_PRODUCT: &str = "design";

/// Discord allows 5 activity updates per 20 seconds
const MIN_INTERVAL: Duration = Duration::from_secs(4);
/// Wait between attempts to reach Discord when it isn't running
const RETRY_AFTER: Duration = Duration::from_secs(15);
/// Party sizes Discord shows as the most people a file can hold, the
/// smallest one with room to spare. Discord only offers invites to a party
/// with a size and room left in it; Figma has no such limit to report
const PARTY_SIZES: [i32; 4] = [10, 25, 50, 100];

/// Party size for `people` in a file: "3 of 10", "12 of 25"
fn party_max(people: i32) -> i32 {
    PARTY_SIZES.into_iter().find(|&max| max > people).unwrap_or(people + 1)
}

/// Name of the selected tool in the toolbar, or null. Figma marks the
/// active tool button with `aria-pressed` or `aria-checked`; its label may
/// carry a shortcut ("Pen – P") or name a tool group ("Move tools")
const TOOL_JS: &str = r#"(() => {
  const tools = [
    "Move", "Hand", "Scale", "Frame", "Section", "Slice", "Rectangle", "Line",
    "Arrow", "Ellipse", "Polygon", "Star", "Image", "Pen", "Pencil", "Text",
    "Comment", "Sticky", "Shape", "Connector", "Marker", "Highlighter",
    "Eraser", "Washi tape", "Stamp", "Table", "Text on path", "Annotation",
    "Measurement",
  ];
  const byName = new Map(tools.map((tool) => [tool.toLowerCase(), tool]));
  // Dev Mode names these after the action
  byName.set("annotate", "Annotation");
  byName.set("measure", "Measurement");
  for (const el of document.querySelectorAll('[aria-pressed="true"], [aria-checked="true"]')) {
    const label = (el.getAttribute("aria-label") || el.getAttribute("data-tooltip") || "")
      .replace(/\s+[–—-]\s+.*$/, "")
      .replace(/\s+tools?$/i, "")
      .trim()
      .toLowerCase();
    if (byName.has(label)) return byName.get(label);
  }
  return null;
})()"#;

/// Where in the file the user is, shown under its name, or null. A
/// function of the file's view (see `tabs::view`), reading only what
/// Figma's panels show: `window.store` is for debugging, and Figma makes
/// each read of it block the page for 5 seconds. Buzz shows an asset's
/// name only on the canvas, so it says which asset it is instead
const SUBTEXT_JS: &str = r#"((view) => {
  // Props of the component `up` levels above `el` in React's tree
  const props = (el, up) => {
    const key = el && Object.keys(el).find((key) => key.startsWith("__reactFiber"));
    let fiber = key && el[key];
    for (let i = 0; fiber && i < up; i++) fiber = fiber.return;
    return fiber?.memoizedProps;
  };
  const text = (selector) => document.querySelector(selector)?.textContent.trim() || null;
  // "3 of 12": the selected item in Slides' or Buzz's carousel. It only
  // draws the items in view, so they're counted in its data
  const position = (carousel) => {
    const item = carousel?.querySelector('[data-testid="carousel-item"]:has([aria-selected="true"])');
    if (!item) return null;
    for (let up = 1; up < 5; up++) {
      const items = props(carousel, up)?.carouselData?.carouselItemsById;
      if (!items) continue;
      const numbers = Object.values(items).map((item) => item.number || 0);
      const number = items[item.getAttribute("value")]?.number;
      if (number) return `${number} of ${Math.max(...numbers)}`;
    }
    return /\d+/.exec(item.querySelector('[aria-selected="true"]').getAttribute("aria-label"))?.[0] ?? null;
  };
  switch (view) {
    case "design":
    case "board": {
      // Design's pages list, else the name on its collapsed header; FigJam's
      // pages button names the page if the board has more than one
      const toggle = document.querySelector('[data-onboarding-key="pages-panel-toggle"]');
      const page = text('[aria-current="page"] [class*="renameableNodeText"]')
        || text('[class*="pagesDropdownButtonText"]')
        || (toggle?.closest("[aria-expanded]")?.getAttribute("aria-expanded") === "false"
          ? toggle.textContent.trim() : null);
      return page;
    }
    // Presenting: "3 / 12" under the slide or frame
    case "proto":
    case "deck":
    case "presenter": {
      const step = /^(\d+)\s*\/\s*(\d+)$/.exec(text('[aria-label="Stepper"] [class*="toolbeltLabel"]') || "");
      return step && `${view === "proto" ? "Frame" : "Slide"} ${step[1]} of ${step[2]}`;
    }
    case "slides": {
      const slide = position(document.querySelector('[data-testid="slides-carousel"]'));
      return slide && `Slide ${slide}`;
    }
    case "buzz": {
      const asset = position(document.querySelector('[data-testid="buzz-carousel"]'));
      return asset && `Asset ${asset}`;
    }
    case "make": {
      const chat = text('[data-testid="chat-thread-row"] [aria-current="true"] span')
        || text('[data-testid="chat-threads-header"] span');
      return chat;
    }
    case "site": {
      // The webpage with the selection in it, else the last one that had it
      const names = new Map();
      for (const row of document.querySelectorAll('[data-testid="left-panel-body"] [data-fpl-audit]')) {
        const page = props(row, 2);
        if (!page?.recordingKey?.startsWith("webpagesList.row")) continue;
        names.set(page.guid, row.textContent.trim());
        if (page.selected) window.__ligmaWebpage = page.guid;
      }
      const name = names.get(window.__ligmaWebpage);
      return name ?? null;
    }
  }
  return null;
})"#;

/// Number of people in the file: Figma's avatars of live sessions in the
/// toolbar, the user's own included (Figma shows one per person), and any
/// "+N" for those that don't fit
const PEOPLE_JS: &str = r#"(() => {
  const sessions = new Set();
  for (const el of document.querySelectorAll("[data-tooltip-user-session-id]")) {
    sessions.add(el.getAttribute("data-tooltip-user-session-id"));
  }
  let more = 0;
  for (const el of document.querySelectorAll('[data-onboarding-key="multiplayer-row-container"] *')) {
    const count = el.children.length ? null : /^\+(\d+)$/.exec(el.textContent.trim());
    if (count) more = Math.max(more, Number(count[1]));
  }
  return Math.max(1, sessions.size + more);
})()"#;

/// Whether file `key` lets anyone but the user edit it, or null until
/// known: its link, the people invited to it, and, outside drafts, to its
/// project and team. Asked of Figma in the background, at most every
/// `SHARED_FOR` ms per file, so each call answers from the last answer.
/// Roles at level 300 and up can edit (999 is the owner)
const SHARED_JS: &str = r#"((key) => {
  const SHARED_FOR = 120000;
  const cache = (window.__ligmaShared ??= {});
  const known = cache[key];
  if ((!known || Date.now() - known.at > SHARED_FOR) && !known?.asking) {
    cache[key] = { value: known?.value ?? null, at: known?.at ?? 0, asking: true };
    const get = async (path) => {
      const response = await fetch(path, { credentials: "include" });
      if (!response.ok) throw new Error(`${path}: ${response.status}`);
      return (await response.json()).meta;
    };
    (async () => {
      const metadata = await get(`/api/file_metadata/${key}`);
      const me = String(metadata.current_team_user?.user_id ?? window.INITIAL_OPTIONS?.user_data?.id);
      const editors = (roles) => (roles ?? []).some((role) => String(role.user_id) !== me && role.level >= 300);
      const team = () => get(`/api/roles/team/${file.team_id}`).then(editors);
      const found = await get(`/api/files/${key}`);
      const file = found.file ?? found;
      // Anyone with the link, or in the organization
      if (file.link_access === "edit" || file.link_access === "org_edit") return true;
      // Anyone in the plan: the organization, or the team's members
      if (file.link_access === "plan_edit" && (file.parent_org_id || (file.team_id && (await team())))) return true;
      if (editors(await get(`/api/roles/file/${key}`))) return true;
      if (!file.folder_id || file.folder_id === metadata.current_team_user?.drafts_folder_id) return false;
      const folder = await get(`/api/folders/${file.folder_id}`).then((found) => found.folder ?? found);
      if (editors(await get(`/api/roles/folder/${file.folder_id}`))) return true;
      // Drafts are invite only
      if (folder.sharing_audience_control === "invite_only" || folder.is_invite_only) return false;
      return !!file.team_id && folder.team_access === "team_edit" && (await team());
    })().then(
      (value) => (cache[key] = { value, at: Date.now() }),
      // Asked again next time
      () => (cache[key] = { value: cache[key].value, at: 0, asking: false, failed: Date.now() }),
    );
  }
  return cache[key]?.value ?? null;
})"#;

/// The open file as a Discord party
#[derive(Clone, PartialEq)]
struct Invite {
    /// Same for everyone in the file, without giving its key away
    party: String,
    /// Handed to whoever joins: `<editor>/<file key>`
    secret: String,
    people: i32,
}

#[derive(Clone, Default, PartialEq)]
struct Status {
    /// Name of the open file. None outside a file (Home, other pages)
    file: Option<String>,
    /// What's done with the file ("Designing", "Presenting", ...)
    verb: &'static str,
    /// Where in the file the user is (the page "Cover", "Slide 3 of 12"),
    /// under its name
    subtext: Option<String>,
    tool: Option<String>,
    /// Whether the Ligma window has focus
    focused: bool,
    /// Only with invites on, in a file
    invite: Option<Invite>,
    /// The app icon picked in settings (`app_icon`), the large image
    app_icon: String,
}

enum Message {
    Status(Status),
    /// The user's answer to Discord user `user` asking to join
    Answer { user: String, invite: bool },
}

pub struct Presence {
    /// Channel to the worker. None when presence is off
    tx: Mutex<Option<Sender<Message>>>,
    /// The settings in effect, for what to show
    settings: Mutex<crate::settings::Settings>,
    /// Files picked from their tab's menu
    choices: Mutex<Choices>,
}

/// Keys of the files picked from their tab's menu, kept in `HIDDEN_FILE`.
/// Each list counts only while files are shown, or hidden, by default
/// (`discordHideFilesByDefault`), so switching keeps both
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Choices {
    /// Hidden although files are shown by default
    hidden: BTreeSet<String>,
    /// Shown although files are hidden by default
    shown: BTreeSet<String>,
}

impl Choices {
    fn is_hidden(&self, key: &str, by_default: bool) -> bool {
        if by_default {
            !self.shown.contains(key)
        } else {
            self.hidden.contains(key)
        }
    }
}

/// The picked files, in the app data folder
const HIDDEN_FILE: &str = "discord-hidden.json";

fn load_choices(app: &AppHandle) -> Choices {
    app.path()
        .app_data_dir()
        .ok()
        .and_then(|dir| std::fs::read_to_string(dir.join(HIDDEN_FILE)).ok())
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

/// Whether the file with key `key` is hidden from Discord
pub fn is_hidden(app: &AppHandle, key: &str) -> bool {
    let presence = app.state::<Presence>();
    let by_default = presence.settings.lock().unwrap().discord_hide_files_by_default;
    let hidden = presence.choices.lock().unwrap().is_hidden(key, by_default);
    hidden
}

/// Hides the file with key `key` from Discord, or shows it again, and
/// saves the change
pub fn set_hidden(app: &AppHandle, key: &str, hidden: bool) {
    let json = {
        let presence = app.state::<Presence>();
        let by_default = presence.settings.lock().unwrap().discord_hide_files_by_default;
        let mut choices = presence.choices.lock().unwrap();
        // The exceptions to the default
        let (keys, add) = if by_default {
            (&mut choices.shown, !hidden)
        } else {
            (&mut choices.hidden, hidden)
        };
        let changed = if add { keys.insert(key.to_owned()) } else { keys.remove(key) };
        if !changed {
            return;
        }
        serde_json::to_string_pretty(&*choices).unwrap()
    };
    if let Ok(dir) = app.path().app_data_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = crate::whole::write(&dir.join(HIDDEN_FILE), &json);
    }
}

/// Whether Discord is being shown anything (`discordRichPresence`)
pub fn is_on(app: &AppHandle) -> bool {
    app.state::<Presence>().tx.lock().unwrap().is_some()
}

fn worker(app: &AppHandle, settings: &crate::settings::Settings) -> Option<Sender<Message>> {
    if CLIENT_ID.is_empty() || !settings.discord_rich_presence {
        return None;
    }
    register_launch(app);
    let (tx, rx) = channel();
    let app = app.clone();
    crate::thread("discord", move || run(&app, rx));
    Some(tx)
}

pub fn start(app: &AppHandle, settings: &crate::settings::Settings) -> Presence {
    Presence {
        tx: Mutex::new(worker(app, settings)),
        settings: Mutex::new(settings.clone()),
        choices: Mutex::new(load_choices(app)),
    }
}

/// Tells Discord how to start Ligma for someone joining a file, the way
/// Discord's own RPC library does. Joining while Ligma runs goes straight
/// to it instead
fn register_launch(_app: &AppHandle) {
    if cfg!(test) {
        return;
    }
    #[cfg(windows)]
    {
        use windows_registry::CURRENT_USER;
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let exe = exe.display().to_string();
        let key = format!(r"Software\Classes\discord-{CLIENT_ID}");
        let _ = CURRENT_USER.create(&key).and_then(|key| {
            key.set_string("", format!("URL:Run game {CLIENT_ID} protocol"))?;
            key.set_string("URL Protocol", "")
        });
        let _ = CURRENT_USER
            .create(format!(r"{key}\DefaultIcon"))
            .and_then(|key| key.set_string("", &exe));
        let _ = CURRENT_USER
            .create(format!(r"{key}\shell\open\command"))
            .and_then(|key| key.set_string("", format!("\"{exe}\"")));
    }
    // A `discord-<id>://` handler, as Discord's RPC library registers on
    // Linux (see desktop_entry.rs)
    #[cfg(target_os = "linux")]
    crate::desktop_entry::register_discord(CLIENT_ID);
    // Discord reads the command from its games folder, if it's installed
    #[cfg(target_os = "macos")]
    {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let discord = std::path::Path::new(&home).join("Library/Application Support/discord");
        if !discord.is_dir() {
            return;
        }
        let games = discord.join("games");
        let command = format!("open -b {}", _app.config().identifier);
        let _ = std::fs::create_dir_all(&games);
        let _ = std::fs::write(
            games.join(format!("{CLIENT_ID}.json")),
            json!({ "command": command }).to_string(),
        );
    }
}

/// Turns presence on or off. Dropping the channel stops the worker, which
/// disconnects from Discord and so clears the status
pub fn apply_settings(app: &AppHandle, settings: &crate::settings::Settings) {
    let presence = app.state::<Presence>();
    *presence.settings.lock().unwrap() = settings.clone();
    let mut tx = presence.tx.lock().unwrap();
    if tx.is_some() != settings.discord_rich_presence {
        *tx = worker(app, settings);
    }
}

/// Reports the active tab to Discord. Call periodically
pub fn sync(app: &AppHandle) {
    let presence = app.state::<Presence>();
    let Some(tx) = presence.tx.lock().unwrap().clone() else {
        return;
    };
    let focused = crate::tabs::any_focused(app);
    let mut settings = presence.settings.lock().unwrap().clone();
    let app_icon = settings.app_icon.clone();
    let Some(active) = crate::tabs::active_file(app) else {
        let _ = tx.send(Message::Status(Status { focused, app_icon, ..Status::default() }));
        return;
    };
    // A hidden file shows as if file names were off
    let hidden = presence.choices.lock().unwrap().is_hidden(&active.key, settings.discord_hide_files_by_default);
    settings.discord_show_file &= !hidden;
    let (verb, presenting) = verb(active.view);
    // An empty name shows as "Designing a file" and so on
    let file = if settings.discord_show_file { active.name } else { String::new() };
    let invite = settings.discord_invites.then(|| Invite {
        party: party_id(&active.key),
        secret: format!("{}/{}", active.editor, active.key),
        people: 1,
    });
    // Presentations have no tools
    let show_tool = !presenting && settings.discord_show_tool;
    let show_subtext = shows_subtext(&settings, active.view);
    if !show_tool && !show_subtext && invite.is_none() {
        let status = Status { file: Some(file), verb, focused, invite, app_icon, ..Status::default() };
        let _ = tx.send(Message::Status(status));
        return;
    }
    // Read over the whole page, so not while the view moves
    let script = format!(
        "window.__ligmaDom?.moving() ? \"moving\" : [{}, {}, {}, {}]",
        if show_tool { TOOL_JS } else { "null" },
        if invite.is_some() { PEOPLE_JS } else { "1" },
        if show_subtext { format!("{SUBTEXT_JS}({:?})", active.view) } else { "null".to_owned() },
        if invite.is_some() { format!("{SHARED_JS}({:?})", active.key) } else { "null".to_owned() },
    );
    let _ = active.webview.eval_with_callback(script, move |json| {
        if json == r#""moving""# {
            return;
        }
        let (tool, people, subtext, shared) =
            serde_json::from_str::<(Option<String>, i32, Option<String>, Option<bool>)>(&json)
                .unwrap_or((None, 1, None, None));
        // No party in a file nobody else can edit, nor until that's known
        let invite = invite
            .clone()
            .filter(|_| shared == Some(true))
            .map(|invite| Invite { people: people.max(1), ..invite });
        let status = Status { file: Some(file.clone()), verb, subtext, tool, focused, invite, app_icon: app_icon.clone() };
        let _ = tx.send(Message::Status(status));
    });
}

/// Whether `settings` show where in the file the user is, for a file shown
/// in `view` (see `tabs::view`). Never without the file's name, which it
/// goes under
fn shows_subtext(settings: &crate::settings::Settings, view: &str) -> bool {
    if !settings.discord_show_file {
        return false;
    }
    match view {
        "design" => settings.discord_show_page,
        "board" => settings.discord_show_figjam_page,
        "slides" | "deck" | "presenter" | "proto" => settings.discord_show_slide,
        "make" => settings.discord_show_chat,
        "buzz" => settings.discord_show_asset,
        "site" => settings.discord_show_webpage,
        _ => false,
    }
}

/// Discord party of the file with key `key`: an FNV-1a hash, the same in
/// every Ligma
fn party_id(key: &str) -> String {
    let hash = format!("ligma:{key}").bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

/// Slug of the tool's icon among the art assets, if it has one
fn tool_icon(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "Move" => "move",
        "Hand" => "hand",
        "Scale" => "scale",
        "Frame" => "frame",
        "Section" => "section",
        "Slice" => "slice",
        "Rectangle" => "rectangle",
        "Line" => "line",
        "Arrow" => "arrow",
        "Ellipse" => "ellipse",
        "Polygon" => "polygon",
        "Star" => "star",
        "Pen" => "pen",
        "Pencil" => "pencil",
        "Text" => "text",
        "Text on path" => "text-on-path",
        "Comment" => "comment",
        "Annotation" => "annotation",
        "Measurement" => "measurement",
        _ => return None,
    })
}

/// What's done with a file shown in `view` (see `tabs::view`), and
/// whether that's presenting it
fn verb(view: &str) -> (&'static str, bool) {
    match view {
        "proto" | "deck" | "presenter" => ("Presenting", true),
        "board" => ("Jamming", false),
        "slides" => ("Decking", false),
        "make" => ("Generating", false),
        "buzz" => ("Buzzing", false),
        "site" => ("Page-building", false),
        "spec" => ("Writing", false),
        _ => ("Designing", false),
    }
}

/// `version` is Ligma's, shown when hovering the logo
fn activity<'a>(status: &'a Status, started: i64, version: &str) -> Activity<'a> {
    // "Designing in <file>", but "Presenting <file>"
    let verb = match status.verb {
        "Presenting" => "Presenting".to_owned(),
        verb => format!("{verb} in"),
    };
    let details = match status.file.as_deref() {
        // "Figma" is the title while the file is still loading
        Some("" | "Figma") => format!("{verb} a file"),
        Some(file) => format!("{verb} {file}"),
        None => "Browsing files".to_owned(),
    };
    // `?v=` so Discord's image proxy, which caches by URL, fetches redrawn
    // icons again after an update
    let large_image = match status.app_icon.as_str() {
        "" | crate::app_icon::DEFAULT => LOGO_URL.to_owned(),
        id => format!("{APP_ICONS_URL}/{id}.png?v={version}"),
    };
    let mut assets = Assets::new().large_image(large_image).large_text(format!("Ligma {version}"));
    let mut activity = Activity::new()
        .name("Ligma")
        .details(details)
        .timestamps(Timestamps::new().start(started));
    // The tool is only the small image, named when hovered
    if let Some((tool, icon)) = status.tool.as_deref().and_then(|tool| Some((tool, tool_icon(tool)?))) {
        let state = if status.focused { "focused" } else { "unfocused" };
        assets = assets
            .small_image(format!("{TOOLS_PRODUCT}-{state}-{icon}"))
            .small_text(format!("{tool} tool"));
    }
    // Discord takes 2 to 128 characters
    if let Some(subtext) = status.subtext.as_deref().filter(|subtext| subtext.chars().count() >= 2) {
        activity = activity.state(subtext.chars().take(128).collect::<String>());
    }
    if let Some(invite) = &status.invite {
        activity = activity
            .party(Party::new().id(invite.party.as_str()).size([invite.people, party_max(invite.people)]))
            .secrets(Secrets::new().join(invite.secret.as_str()));
    }
    activity.assets(assets)
}

/// Handles an event Discord sent (see `subscribe`)
fn on_event(app: &AppHandle, message: &Value, file: Option<&str>) {
    let data = &message["data"];
    match message["evt"].as_str() {
        // The user joined a friend's file, maybe starting Ligma for it
        Some("ACTIVITY_JOIN") => {
            if let Some(secret) = data["secret"].as_str() {
                let (app, secret) = (app.clone(), secret.to_owned());
                // Off this thread: opening a tab waits on the main thread
                std::thread::spawn(move || crate::tabs::open_shared(&app, &secret));
            }
        }
        // A friend asked to join the user's file
        Some("ACTIVITY_JOIN_REQUEST") => {
            if !app.state::<Presence>().settings.lock().unwrap().discord_join_requests {
                return;
            }
            let user = &data["user"];
            let Some(id) = user["id"].as_str() else {
                return;
            };
            let name = [&user["global_name"], &user["username"]]
                .into_iter()
                .find_map(|name| name.as_str().filter(|name| !name.is_empty()))
                .unwrap_or("Someone");
            let file = match file {
                Some("" | "Figma") | None => "your file".to_owned(),
                Some(file) => file.to_owned(),
            };
            let (app, id) = (app.clone(), id.to_owned());
            crate::prompt::show(
                &app.clone(),
                "Join Request",
                format!(
                    "{name} asked on Discord to join {file}. If you invite them, it opens in \
                     their Ligma, for them to see if they have access."
                ),
                &["Ignore", "Invite"],
                move |choice| {
                    let invite = choice == Some(1);
                    let tx = app.state::<Presence>().tx.lock().unwrap().clone();
                    if let Some(tx) = tx {
                        let _ = tx.send(Message::Answer { user: id, invite });
                    }
                },
            );
        }
        _ => {}
    }
}

/// Connects to Discord and subscribes to the events `on_event` handles
fn connect() -> std::io::Result<Ipc> {
    let mut ipc = Ipc::connect(CLIENT_ID)?;
    ipc.subscribe("ACTIVITY_JOIN")?;
    ipc.subscribe("ACTIVITY_JOIN_REQUEST")?;
    Ok(ipc)
}

fn run(app: &AppHandle, rx: Receiver<Message>) {
    let mut client: Option<Ipc> = None;
    let mut retry_at = Instant::now();
    let mut wanted = Status::default();
    // What Discord shows. None after connecting, so it gets sent again
    let mut shown: Option<Status> = None;
    let mut sent_at: Option<Instant> = None;
    // The elapsed time restarts with each file, and when presenting starts
    // or stops
    let mut started = ((None, ""), now_ms());
    // Answers to join requests, to send
    let mut answers = Vec::new();
    loop {
        let mut message = match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(message) => Some(message),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(mut client) = client {
                    let args = json!({ "pid": std::process::id(), "activity": null });
                    let _ = client.command("SET_ACTIVITY", args);
                }
                return;
            }
        };
        while let Some(next) = message.take().or_else(|| rx.try_recv().ok()) {
            match next {
                Message::Status(status) => wanted = status,
                Message::Answer { user, invite } => answers.push((user, invite)),
            }
        }
        if let Some(ipc) = &mut client {
            let mut talk = || -> std::io::Result<()> {
                for (user, invite) in answers.drain(..) {
                    let cmd = if invite { "SEND_ACTIVITY_JOIN_INVITE" } else { "CLOSE_ACTIVITY_REQUEST" };
                    ipc.command(cmd, json!({ "user_id": user }))?;
                }
                // Also Discord's responses to commands, which go unread
                while let Some(message) = ipc.poll()? {
                    on_event(app, &message, shown.as_ref().and_then(|shown| shown.file.as_deref()));
                }
                Ok(())
            };
            if talk().is_err() {
                // Discord quit. Reconnect on the next tick
                client = None;
                shown = None;
            }
        }
        if shown.as_ref() == Some(&wanted) || sent_at.is_some_and(|at| at.elapsed() < MIN_INTERVAL) {
            continue;
        }
        if client.is_none() {
            if Instant::now() < retry_at {
                continue;
            }
            match connect() {
                Ok(new) => client = Some(new),
                Err(_) => {
                    retry_at = Instant::now() + RETRY_AFTER;
                    continue;
                }
            }
        }
        let key = (wanted.file.clone(), wanted.verb);
        if started.0 != key {
            started = (key, now_ms());
        }
        let version = app.package_info().version.to_string();
        let args = json!({ "pid": std::process::id(), "activity": activity(&wanted, started.1, &version) });
        let ok = client
            .as_mut()
            .is_some_and(|client| client.command("SET_ACTIVITY", args).is_ok());
        sent_at = Some(Instant::now());
        if ok {
            shown = Some(wanted.clone());
        } else {
            // Discord quit. Reconnect on the next change or tick
            client = None;
            shown = None;
        }
    }
}
