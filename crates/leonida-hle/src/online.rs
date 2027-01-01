//! Playing together (F1 > Online), with the co-op engine of Menyoo DX12 (crate `leonida_coop`;
//! docs/credits.md): direct over UDP, or with a room code through Menyoo's public relays.
//!
//! **Nothing happens for a player who plays alone.** Until Host or Join is chosen in F1 the
//! engine has neither the title's address nor its table, no thread of it runs, no socket is
//! open and no byte of the title is changed: [`provide`] only keeps where the title is and how
//! to hook it. [`go`] is the one way in. `LEONIDA_ONLINE=0` takes the tab away and makes it
//! refuse too. (The F4 menu's « Money » asks the title for cash with that table where there is none to add to: it is read
//! then, and still not handed to the engine: [`the_title`].)
//!
//! What the first Host or Join does, on a thread of its own: checks that the title is the build
//! the engine's addresses are for, hands them over ([`attach`]), has the title's update step
//! call [`step`] (`apps/leonida/src/game_actions/online.rs`), copies the saves aside
//! (`xgamesave::copy_saves`) and connects.
//!
//! What a session shows over the game, F1 closed: `crate::online_hud`.
//!
//! What other players cannot do to this one's game: `leonida_coop::guard`.
//!
//! Who comes in shows the invitation's secret (`leonida_coop::invite`): what is copied, shown and
//! taken here is the whole invitation, and none of it goes into a log ([`for_log`]).
//!
//! A session is free roam or the host's story ([`Mode`]); a guest says yes to a story twice, by
//! joining and once told that it is one ([`accept_story`]).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use leonida_coop::invite::{self, Found, Why};
use leonida_coop::menu::BRIDGE;
use leonida_coop::{config, coop, hook, trainer, trainer::RvaTable};
use leonida_core::i18n::{format, text as t};

/// The switch: on unless `LEONIDA_ONLINE` is `0` (or `off`).
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| enabled_with(std::env::var("LEONIDA_ONLINE").ok().as_deref()))
}

fn enabled_with(value: Option<&str>) -> bool {
    !value
        .map(str::trim)
        .is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("off"))
}

/// Whether the title is still making an entity, as far as the engine knows the title: from the first session of a run on.
pub fn is_being_made(entity: usize) -> bool {
    hook::leonida_is_being_made_here(entity)
}

/// Whether a session does without the F4 menu what it does with it: unless `LEONIDA_ONLINE_WITHOUT_MENU=0`. (The menu's
/// own hook in the title is there only for who had the menu on as the game started, which is off at first.)
pub fn without_menu() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| enabled_with(std::env::var("LEONIDA_ONLINE_WITHOUT_MENU").ok().as_deref()))
}

/// The running title, as the engine needs it.
pub struct Title {
    /// Where its image is mapped, and the image's size.
    pub base: usize,
    pub size: usize,
    /// Whether it is the build the engine's addresses are for.
    pub known: bool,
    /// Has the title's update step call [`step`]; asked once, at the first session.
    pub hook: Box<dyn Fn() -> Result<(), String> + Send + Sync>,
    /// The vehicle this player is on their way into and the seat (0 the wheel), with their character before them;
    /// called in [`step`].
    pub gets_into: fn() -> Option<(u64, u64, i32)>,
    /// Whether this player is on their way out of the vehicle they are in; called in [`step`].
    pub gets_out: fn() -> bool,
    /// The indicators that are on of the vehicle a script's reference names (1 left, 2 right), and to have them so.
    pub lamps: fn([u64; 2]) -> Option<u8>,
    pub set_lamps: fn([u64; 2], u8),
}

static TITLE: OnceLock<Title> = OnceLock::new();
/// The engine has the title's address and table.
static ATTACHED: AtomicBool = AtomicBool::new(false);
/// The title's update step calls [`step`].
static HOOKED: AtomicBool = AtomicBool::new(false);
/// A panic in the engine's work: nothing more of it runs in the title but its cleaning.
static BROKEN: AtomicBool = AtomicBool::new(false);
/// After one: what the session made of the title is still being taken back ([`hook::leonida_clean_up`]).
static CLEANS: AtomicBool = AtomicBool::new(false);
/// A connection is being made; and the player left meanwhile.
static BUSY: AtomicBool = AtomicBool::new(false);
static GIVEN_UP: AtomicBool = AtomicBool::new(false);
/// A session was on at the last look ([`look_for_an_end`]).
static WAS_ON: AtomicBool = AtomicBool::new(false);
/// The last thing to tell the player (an error, a session that ended), and when it was told.
static NOTE: Mutex<(String, Option<Instant>)> = Mutex::new((String::new(), None));

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where the title is and how to hook it, before it runs. Keeps it and does nothing else.
pub fn provide(title: Title) {
    if enabled() {
        let _ = TITLE.set(title);
    }
}

fn attached() -> bool {
    ATTACHED.load(Ordering::Acquire)
}

/// Whether the title's update step has something of ours to do ([`step`]). Lock-free, and one
/// load while no session was ever asked for.
pub fn wants_step() -> bool {
    let broken = BROKEN.load(Ordering::Relaxed);
    attached() && if broken { CLEANS.load(Ordering::Acquire) } else { hook::leonida_needs_tick() }
}

/// At each of the title's updates once it is hooked, in a session or not: whose streets these are, for how many people
/// and cars this player wants is for their own ([`crate::population`]).
pub fn each_update() {
    crate::population::streets_are_anothers(own_streets_away());
}

/// The engine's work of one update, on the title's own thread at its point of rest.
pub fn step() {
    static IN_STEP: AtomicBool = AtomicBool::new(false);
    // The title may run its update on one worker while another is still in ours.
    if !wants_step() || IN_STEP.swap(true, Ordering::AcqRel) {
        return;
    }
    let _over = DownAgain(&IN_STEP);
    if BROKEN.load(Ordering::Relaxed) {
        // (Its parts are guarded one by one; what fails around them ends it.)
        let more = catch_unwind(hook::leonida_clean_up).unwrap_or(false);
        if !more {
            tracing::info!("online: what the session had made of the game is gone");
        }
        CLEANS.store(more, Ordering::Release);
        return;
    }
    BRIDGE.menu_open.store(input_is_elsewhere(), Ordering::Relaxed);
    BRIDGE.window_behind.store(!leonida_menu::poll::focused(), Ordering::Relaxed);
    if catch_unwind(AssertUnwindSafe(hook::leonida_tick)).is_err() {
        broke();
    }
    // (Without the menu our caller is one that nothing may unwind out of: a message would end the game.)
    if catch_unwind(say_what_came_of_it).is_err() && !SAYS_BADLY.swap(true, Ordering::Relaxed) {
        tracing::error!("online: what a step had to say to the player failed; the session goes on");
    }
}

/// What a step had to say failed, and the log has it.
static SAYS_BADLY: AtomicBool = AtomicBool::new(false);

/// A mark that is down again once this is gone, whatever its step ended by: left up by a panic, no step was taken any more,
/// and the session stood still.
struct DownAgain(&'static AtomicBool);

impl Drop for DownAgain {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The rest of a step: what the player is told of the engine's work.
fn say_what_came_of_it() {
    #[cfg(test)]
    tests::a_step_says();
    if let Some(said) = hook::leonida_race_said() {
        let why = match said {
            hook::RaceSaid::Started => String::new(),
            hook::RaceSaid::NoPoint => t("online.err.no_point").to_owned(),
            hook::RaceSaid::Not => t("online.err.no_race").to_owned(),
        };
        if !why.is_empty() {
            crate::online_hud::tell(why.clone());
        }
        tell(why);
    }
    look_at_the_relay();
    if coop::leonida_host_is_slow() {
        crate::online_hud::tell(t("online.hud.host_slow").to_owned());
        tell(t("online.hud.host_slow").to_owned());
    }
    if hook::leonida_world_went_on() {
        crate::online_hud::tell(t("online.hud.goes_on").to_owned());
    }
    look_at_the_stories();
    look_at_the_streets();
    together::step();
}

/// The player's story stands elsewhere than the host's (or a guest's than the player's): said once a session, in the
/// game and in F1, where it stays to be read ([`another_story`]).
fn look_at_the_stories() {
    static SAID: AtomicBool = AtomicBool::new(false);
    let another = another_story();
    if SAID.swap(another, Ordering::Relaxed) || !another {
        return;
    }
    tracing::info!("online: the host's story and a guest's are not at the same mission");
    crate::online_hud::tell(t("online.hud.other_story").to_owned());
}

/// What this player chose of the cars and people of the streets is in the log, for what two players see is found out from both of theirs; and a guest is
/// told where the host keeps the streets to themselves: beside each other, each saw another world and nothing said why.
fn look_at_the_streets() {
    static CHOSEN: Mutex<Option<(bool, bool, bool)>> = Mutex::new(None);
    static SAID: AtomicBool = AtomicBool::new(false);
    let is = active().then(|| (hosting(), shares_everything(), streets_chosen()));
    let was = std::mem::replace(&mut *lock(&CHOSEN), is);
    if let Some((host, everything, streets)) = is.filter(|_| is != was) {
        let who = if host { "the host" } else { "a guest" };
        tracing::info!(
            "online: this player is {who}; share everything {}{}",
            if everything { "on" } else { "off" },
            match (host, streets) {
                (true, true) => ", shared traffic and people on",
                (true, false) => ", shared traffic and people off",
                _ => "",
            }
        );
    }
    let keeps = is.is_some() && hook::leonida_host_keeps_the_streets();
    if keeps && !SAID.swap(true, Ordering::Relaxed) {
        tracing::info!("online: beside the host and nothing of their streets comes: the host does not share them");
        crate::online_hud::tell(t("online.hud.host_keeps_streets").to_owned());
    } else if is.is_none() {
        SAID.store(false, Ordering::Relaxed);
    }
}

/// Whether the stories of this player and of the host (for the host: of a guest) were not at the same mission as they met.
pub fn another_story() -> bool {
    active() && coop::leonida_another_story()
}

/// Whether what is held is for something else than the player's character: F1 or a line being typed (the chat, the
/// trainer's search), or the title's pause menu or map, behind which the world goes on with a friend there. The engine
/// asks Windows itself for F and the mouse's buttons, and [`BRIDGE`] for the pad's.
fn input_is_elsewhere() -> bool {
    crate::settings::keyboard_taken() || leonida_menu::typing() || crate::mousehook::is_title_menu_open()
}

/// The room's relay says nothing any more, or answers again: said once, in the game and in F1.
fn look_at_the_relay() {
    static GONE: AtomicBool = AtomicBool::new(false);
    let gone = coop::leonida_relay_gone();
    if GONE.swap(gone, Ordering::Relaxed) == gone || !active() {
        return;
    }
    let said = t(if gone { "online.relay.gone" } else { "online.relay.back" });
    crate::online_hud::tell(said.to_owned());
    tell(said.to_owned());
}

/// The engine's work ended in a panic: the session is closed at once, the next updates of the title take back what it had
/// made of the game, and no other session starts until the game is started again.
fn broke() {
    BROKEN.store(true, Ordering::Relaxed);
    CLEANS.store(true, Ordering::Release);
    tracing::error!("online: the engine failed; the session is closed and nothing more of it runs");
    let _ = catch_unwind(coop::leave_lobby_and_queue_despawns);
    // (This is why it ended, and what is said.)
    WAS_ON.store(false, Ordering::Release);
    tell(t("online.err.broken").to_owned());
}

/// The pad as the title last read it (GameInput's buttons, triggers 0 to 1): what the engine
/// sends of aiming and firing. Kept only once a session was asked for.
pub(crate) fn pad(buttons: u32, left_trigger: f32, right_trigger: f32) {
    if !attached() {
        return;
    }
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u32;
    BRIDGE.pad_buttons.store(buttons, Ordering::Relaxed);
    BRIDGE
        .pad_lt_u8
        .store(byte(left_trigger), Ordering::Relaxed);
    BRIDGE
        .pad_rt_u8
        .store(byte(right_trigger), Ordering::Relaxed);
}

/// The engine's table, if it is this title's.
fn table_of(title: &Title) -> Option<RvaTable> {
    let table = RvaTable::leonida_embedded();
    let there = |at: u64| -> Option<[u8; 5]> {
        let at = usize::try_from(at).ok().filter(|at| at + 5 <= title.size)?;
        // (A repair of ours may have made this very call go to itself first: the title's own bytes count.)
        // SAFETY: five bytes inside the title's mapped image.
        leonida_loader::call_before(title.base + at).or_else(|| Some(unsafe { ((title.base + at) as *const [u8; 5]).read_unaligned() }))
    };
    (title.known && table.loaded && table.leonida_matches(there)).then_some(table)
}

/// Where the title is and the engine's table of it, for what needs no session: those the engine has, or the same two read
/// here, once, while it has none. It is not attached by that: no guard goes up, nothing is hooked and no step is taken.
fn the_title() -> Option<(u64, Arc<RvaTable>)> {
    static ALONE: OnceLock<Option<Arc<RvaTable>>> = OnceLock::new();
    hook::leonida_attached().or_else(|| {
        let title = TITLE.get()?;
        let table = ALONE.get_or_init(|| table_of(title).map(Arc::new)).clone()?;
        Some((title.base as u64, table))
    })
}

/// Gives the engine the title's address and its table, once, and hooks the title's update.
fn attach(settings: &Path) -> Result<(), String> {
    if BROKEN.load(Ordering::Relaxed) {
        return Err(t("online.err.broken").to_owned());
    }
    let title = TITLE
        .get()
        .ok_or_else(|| t("online.err.no_game").to_owned())?;
    if !attached() {
        let table = table_of(title).ok_or_else(|| t("online.err.build").to_owned())?;
        config::leonida_set_stuff_dir(folder(settings));
        // Whether « everybody here » of a host takes this player along, or only asks them, is
        // `leonida_coop::guard`'s to say. No room of theirs is listed publicly.
        coop::set_accept_summons(true);
        coop::set_lobby_public(false);
        coop::leonida_share_traffic(shares_traffic(shares_everything()));
        // What the engine reads may be away for a moment, while the runtime changes a view of title memory.
        trainer::leonida_memory_comes_back(leonida_gpu::title_memory_comes_back);
        hook::leonida_attach(title.base as u64, table);
        hook::leonida_gets_in_and_out(title.gets_into, title.gets_out);
        hook::leonida_lamps(title.lamps, title.set_lamps);
        ATTACHED.store(true, Ordering::Release);
        tracing::info!("online: the engine has the title's addresses");
    }
    if !HOOKED.load(Ordering::Acquire) {
        (title.hook)().map_err(|why| {
            tracing::warn!("online: the title's update could not be hooked: {why}");
            t("online.err.hook").to_owned()
        })?;
        HOOKED.store(true, Ordering::Release);
    }
    Ok(())
}

/// The folder of what the sessions leave on disk, beside `settings.ini`.
fn folder(settings: &Path) -> PathBuf {
    settings.with_file_name("online")
}

/// Whether missions may be played together: unless `LEONIDA_ONLINE_STORY=0`.
pub fn story_open() -> bool {
    static OPEN: OnceLock<bool> = OnceLock::new();
    *OPEN.get_or_init(|| story_open_with(std::env::var("LEONIDA_ONLINE_STORY").ok().as_deref()))
}

fn story_open_with(value: Option<&str>) -> bool {
    enabled_with(value)
}

/// What a session is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Free,
    /// The host's missions, for this many players.
    Story(u8),
}

impl Mode {
    /// In the order the tab shows them.
    pub const ALL: [Mode; 3] = [Mode::Free, Mode::Story(2), Mode::Story(4)];

    pub fn can_be_chosen(self) -> bool {
        self == Mode::Free || story_open()
    }

    /// Its name, as in "Story for 2".
    pub fn text(self) -> String {
        match self {
            Mode::Free => t("online.mode.free").to_owned(),
            Mode::Story(n) => format("online.mode.story", &[&n]),
        }
    }
}

/// The fewest and the most players of a session, the host included. The engine and its relay hold
/// to the same limit ([`leonida_coop::MAX_LOBBY_PLAYERS`]).
pub const PLAYERS_LEAST: u8 = 2;
pub const PLAYERS_MOST: u8 = leonida_coop::MAX_LOBBY_PLAYERS;

/// What a host chose for the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    pub mode: Mode,
    /// The most players; a story has its own number.
    pub players: u8,
    /// Whether the players may shoot each other.
    pub shoot: bool,
    /// Whether the stars of one, the passers-by and traffic, and the time and weather are everybody's.
    pub stars: bool,
    pub streets: bool,
    pub world: bool,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            mode: Mode::Free,
            players: PLAYERS_MOST,
            shoot: false,
            stars: false,
            streets: true,
            world: true,
        }
    }
}

impl Rules {
    /// As the engine takes them: a story only where it can be chosen, a number within the limits.
    fn for_engine(self) -> coop::HostRules {
        let story = match self.mode {
            Mode::Story(n) if self.mode.can_be_chosen() => Some(n),
            _ => None,
        };
        coop::HostRules {
            story,
            players: self.players.clamp(PLAYERS_LEAST, PLAYERS_MOST),
            shoot: self.shoot,
            stars: self.stars,
            streets: self.streets,
            world: self.world,
        }
    }
}

/// What the player asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// A session friends join with a room code.
    HostCode,
    /// A session friends join by this PC's address, on this UDP port.
    HostDirect(u16),
    /// A room code, an address or an invite, as [`join_text`] gave it.
    Join(String),
}

/// Hosts (by `rules`) or joins as `name`, on a thread of its own; how it went is in [`status`] and
/// [`note`]. `Err`: not started, and why.
pub fn go(settings: &Path, ask: Ask, name: &str, rules: Rules) -> Result<(), String> {
    #[cfg(test)]
    coop::leonida_stay_on_this_pc();
    if !enabled() {
        return Err(t("online.err.off").to_owned());
    }
    // (A guest's session waits for its host for a while: one whose host had started again, and who had typed the new
    // invitation by then, was told that they are in a session, and a moment later that it is over. One with its host in
    // it, or this player's own, is not lost by what is typed.)
    let goes_over = matches!(ask, Ask::Join(_)) && coop::leonida_host_is_silent();
    if active() && !goes_over {
        return Err(t("online.err.already").to_owned());
    }
    if BUSY.swap(true, Ordering::AcqRel) {
        return Err(t("online.status.connecting").to_owned());
    }
    if active() {
        tracing::info!("online: the session before, whose host is not heard, is left for the one that is asked for");
        leave();
    }
    GIVEN_UP.store(false, Ordering::Release);
    tell(String::new());
    let (settings, name) = (settings.to_owned(), name.to_owned());
    let started = std::thread::Builder::new()
        .name("leonida-online".into())
        .spawn(move || {
            let done = catch_unwind(AssertUnwindSafe(|| connect(&settings, ask, &name, rules)))
                .unwrap_or_else(|_| Err(t("online.err.broken").to_owned()));
            if GIVEN_UP.load(Ordering::Acquire) {
                coop::leave_lobby_and_queue_despawns();
            } else if let Err(why) = done {
                tell(why);
            }
            WAS_ON.store(active(), Ordering::Release);
            if active() {
                crate::online_hud::begin();
            }
            BUSY.store(false, Ordering::Release);
        });
    started.map(|_| ()).map_err(|e| {
        BUSY.store(false, Ordering::Release);
        e.to_string()
    })
}

/// Whether hosting may ask the router to open a UDP port (UPnP, NAT-PMP): only when the player
/// ticked it in F1 > Online; set before each [`go`]. A flag the engine reads, nothing more: no
/// thread, socket or byte of the title before a session.
pub fn allow_port_mapping(allowed: bool) {
    coop::set_port_mapping_allowed(allowed);
}

/// Whether what one player does for everybody reaches this one: what they spawn, being brought to
/// another, the wanted level, the radio, games and effects ([`share::set_everything`]). The player's choice in
/// F1 > Online, set before each [`go`] and at once when it changes.
pub fn set_share_everything(on: bool) {
    share::set_everything(on);
    coop::leonida_share_traffic(shares_traffic(on));
}

/// Whether the host's passers-by and traffic are everybody's, « share everything » being on or not:
/// with it, unless `LEONIDA_ONLINE_TRAFFIC=0`.
fn shares_traffic(everything: bool) -> bool {
    static ALLOWED: OnceLock<bool> = OnceLock::new();
    everything && *ALLOWED.get_or_init(|| enabled_with(std::env::var("LEONIDA_ONLINE_TRAFFIC").ok().as_deref()))
}

pub fn shares_everything() -> bool {
    share::everything()
}

/// How long a connection is waited for: the engine's own waits (two relays asked in turn, then
/// a relay on this PC) all end sooner.
const CONNECT_MAX: Duration = Duration::from_secs(60);

fn connect(settings: &Path, ask: Ask, name: &str, rules: Rules) -> Result<(), String> {
    attach(settings)?;
    let kept = copies::keep_saves(&folder(settings)).map_err(|e| {
        tracing::warn!("online: the saves could not be copied: {e}");
        format("online.err.saves", &[&e])
    })?;
    if kept == 0 {
        tracing::warn!("online: no save was found to copy; the session goes on without a copy");
        tell(t("online.no_saves").to_owned());
    }
    let_the_last_one_end();
    if GIVEN_UP.load(Ordering::Acquire) {
        return Ok(());
    }
    let host = !matches!(ask, Ask::Join(_));
    together::forget();
    coop::leonida_begin(host.then(|| rules.for_engine()), story_open());
    coop::leonida_older_players_are_told(&words_for_older());
    coop::leonida_carry(None);
    let started = match ask {
        Ask::HostDirect(port) => {
            coop::host_lobby(port, name).map_err(|e| plain(&e))?;
            // As a room's is by the engine.
            if let Some(invitation) = invite() {
                copy(&invitation);
            }
            return Ok(());
        }
        Ask::HostCode => coop::start_host_session_smart_async(name.to_owned()),
        Ask::Join(text) => {
            // A host may let the players shoot each other, a changed one at any time, and what
            // that costs stays in this player's save. Among friends (everything shared) a guest
            // plays by the host's rule; else they neither hurt nor are hurt until they say
            // otherwise themselves.
            coop::set_passive_mode(!share::everything());
            // Without a whole secret it goes as before there were any: the host may know of none.
            let (to, found) = invite::split(&text);
            coop::leonida_carry(match found {
                Found::Whole(secret) => Some(secret),
                Found::None | Found::Cut => None,
            });
            coop::start_join_smart_async(to, name.to_owned())
        }
    };
    if !started {
        return Err(t("online.status.connecting").to_owned());
    }
    let since = Instant::now();
    while coop::is_connecting() && since.elapsed() < CONNECT_MAX {
        std::thread::sleep(Duration::from_millis(50));
    }
    if active() {
        return Ok(());
    }
    // (In, and turned away before this looked.)
    Err(turned_away().unwrap_or_else(|| plain(&last_error())))
}

/// The end of the session before is waited for this long.
const LAST_ONE_ENDS_WITHIN: Duration = Duration::from_secs(2);

/// What a session changed for this player is given back by the title's next update, and what it made goes then: that is
/// waited for before another one begins. It is this module's own thread that waits, not the one of the updates. While the
/// title loads there are none: it is owed then, and done at the first one ([`hook::leonida_tick`]).
fn let_the_last_one_end() {
    let since = Instant::now();
    while coop::leonida_end_waits() && since.elapsed() < LAST_ONE_ENDS_WITHIN && !GIVEN_UP.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Why the host did not let this player in, when it was that.
fn turned_away() -> Option<String> {
    let key = match coop::leonida_refused()? {
        Why::Short => "online.err.invite_short",
        Why::Wrong => "online.err.invite_wrong",
        Why::Full => "online.err.full",
        Why::Over => "online.done.ended",
        Why::Version => "online.err.version",
        Why::Silent => "online.err.host_silent",
    };
    Some(t(key).to_owned())
}

/// What is said of a session that ended without the player leaving it.
pub(crate) fn ended() -> String {
    turned_away().unwrap_or_else(|| t("online.done.ended").to_owned())
}

/// For a player whose game knows nothing of invitations, in its chat: in this player's language,
/// which is likely theirs, and in English. The chat takes 120 bytes.
fn words_for_older() -> String {
    const ENGLISH: &str = "Copy the whole invite (Mandy 2.2.0+)";
    in_both(t("online.invite_old"), ENGLISH)
}

fn in_both(ours: &str, english: &str) -> String {
    if ours == english { ours.to_owned() } else { format!("{ours} / {english}") }
}

/// The engine's last word on why there is no session (English, its own).
fn last_error() -> String {
    let said = coop::drain_async_toasts().pop().map(|(_, body)| body);
    coop::last_connection_error().or(said).unwrap_or_default()
}

/// The engine's reason in the player's words: the usual ones said plainly, another only in the log.
fn plain(reason: &str) -> String {
    let low = reason.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    if has(&["kicked", "banned"]) {
        t("online.err.sent_away").to_owned()
    } else if has(&["rate limit", "limit reached"]) {
        t("online.err.busy").to_owned()
    } else if has(&["not found", "expired"]) {
        t("online.err.no_room").to_owned()
    } else if has(&["is full"]) {
        t("online.err.full").to_owned()
    } else if has(&["password"]) {
        t("online.err.password").to_owned()
    } else if has(&["timed out", "timeout", "no reply", "no local relay", "did not respond", "unreachable", "resolve"]) || low.is_empty()
    {
        t("online.err.no_answer").to_owned()
    } else {
        // (English, and for who reads a report.)
        tracing::warn!("online: no session: {reason}");
        t("online.err.other").to_owned()
    }
}

/// Leaves the session, or gives up the connection being made. The other players' characters go
/// at the title's next update.
pub fn leave() {
    GIVEN_UP.store(true, Ordering::Release);
    WAS_ON.store(false, Ordering::Release);
    if attached() {
        coop::leave_lobby_and_queue_despawns();
    }
}

/// As the game ends: the others are told, where a session is on, instead of finding out after twenty seconds of silence.
/// `most` is what the end waits for it: a network that does not answer holds nobody up.
pub(crate) fn leave_within(most: Duration) {
    if !active() && !connecting() {
        return;
    }
    if in_time(most, leave) {
        tracing::info!("online: the session was left as the game ends");
    } else {
        tracing::warn!("online: the game ends before the session was left");
    }
}

/// Does `work` on a thread of its own and waits `most` for it: whether it was done by then.
fn in_time(most: Duration, work: impl FnOnce() + Send + 'static) -> bool {
    let (done, is_done) = std::sync::mpsc::channel::<()>();
    let there = std::thread::Builder::new().name("leonida: goodbye".into()).spawn(move || {
        work();
        let _ = done.send(());
    });
    there.is_ok() && is_done.recv_timeout(most).is_ok()
}

/// Whether a session is on. Lock-free.
pub fn active() -> bool {
    attached() && coop::is_active()
}

/// Whether the player is not the one who left the last session: it ended by itself.
pub(crate) fn ended_by_itself() -> bool {
    !active() && !GIVEN_UP.load(Ordering::Acquire)
}

/// Whether a connection is being made.
pub fn connecting() -> bool {
    BUSY.load(Ordering::Acquire)
}

/// Whether that connection was given up: the engine's wait on the network may last a few seconds
/// more.
pub(crate) fn giving_up() -> bool {
    connecting() && GIVEN_UP.load(Ordering::Acquire)
}

/// What the player is told last; empty when there is nothing.
pub fn note() -> String {
    note_within(Duration::MAX)
}

/// [`note`], if it was told no longer than `within` ago.
pub(crate) fn note_within(within: Duration) -> String {
    look_for_an_end();
    let (said, at) = &*lock(&NOTE);
    if at.is_some_and(|at| at.elapsed() <= within) { said.clone() } else { String::new() }
}

/// What the player is told when some of the engine's hooks could not be placed in this title: the
/// session goes on without what they do. The log names them.
pub fn left_out() -> Option<String> {
    (active() && hook::leonida_refused_hooks() != 0).then(|| t("online.partly").to_owned())
}

fn tell(what: String) {
    *lock(&NOTE) = (what, Some(Instant::now()));
}

/// A session that ended without the player leaving it (the host left, the room closed) is said.
fn look_for_an_end() {
    if connecting() || !attached() {
        return;
    }
    let on = active();
    if WAS_ON.swap(on, Ordering::AcqRel) && !on {
        tell(ended());
    }
}

/// Whether this player hosts the session on.
pub fn hosting() -> bool {
    active() && coop::current_mode() == coop::COOP_MODE_HOST
}

/// What the session on is for this player; none at the door ([`story_offered`]) or without one.
pub fn mode() -> Option<Mode> {
    (active() && !coop::leonida_at_the_door())
        .then(|| coop::leonida_story().map_or(Mode::Free, Mode::Story))
}

/// The host's story this player has not said yes to, for how many: while it is not, a guest just
/// come is shown nothing of the host's world and nothing of it is changed.
pub fn story_offered() -> Option<u8> {
    active().then(coop::leonida_story_offered).flatten()
}

/// Says yes to the host's story. False when there is none, or none can be played yet.
pub fn accept_story() -> bool {
    active() && story_open() && coop::leonida_story_yes()
}

/// Whether the players may shoot each other: the host's word.
pub fn shooting() -> bool {
    active() && coop::effective_friendly_fire()
}

/// The host lets the players shoot each other, or not.
pub fn set_shooting(on: bool) {
    if hosting() {
        coop::set_friendly_fire(on);
    }
}

/// The host's passers-by and traffic are everybody's, or their own: the choice, which *Share everything* goes before.
pub fn streets_chosen() -> bool {
    coop::leonida_host_streets()
}

pub fn set_streets(on: bool) {
    if hosting() {
        coop::leonida_host_shares_streets(on);
    }
}

/// The host's time and weather are everybody's, or their own. A story has the host's.
pub fn set_world(on: bool) {
    if hosting() && mode() == Some(Mode::Free) {
        coop::set_sync_world(on);
    }
}

pub use hook::FriendPin;

/// Whether the other players stand on the minimap, the map and the compass.
pub fn set_friends_marked(on: bool) {
    hook::set_friends_marked(on);
}

/// When a friend has the title's pin on the picture; it hangs on their mark, so without that there is none.
pub fn set_friend_pin(when: FriendPin) {
    hook::set_friend_pin(when);
}

/// Whether nobody may hurt this player, nor they anybody.
pub fn untouched() -> bool {
    active() && coop::passive_mode_enabled()
}

pub fn set_untouched(on: bool) {
    if active() {
        coop::set_passive_mode(on);
    }
}

/// Whether the streets are the same for everybody: what does come to a guest, not what is chosen.
pub fn traffic_shared() -> bool {
    active() && coop::leonida_traffic_shared(hosting())
}

/// Whether this game's own cars and passers-by are to stay away: a guest's, while the host's are in their streets.
pub fn own_streets_away() -> bool {
    active() && coop::leonida_streets_are_the_hosts()
}

/// Whether the time and the weather are the host's for everybody.
pub fn world_shared() -> bool {
    active() && coop::effective_sync_world()
}

/// Whether a race is on.
pub fn racing() -> bool {
    active() && coop::leonida_racing()
}

/// The host starts a race to the point placed on the map (at the title's next update, which says
/// in [`note`] why not), or stops the one on. Nobody is moved.
pub fn race(on: bool) {
    if !hosting() {
        return;
    }
    if on {
        tell(String::new());
        hook::leonida_ask_race();
    } else {
        coop::leonida_stop_race();
    }
}

/// Where the next race ends, for a test with no mouse to place a point on the map: metres east and
/// north. False: not a place of the game's world.
pub(crate) fn race_point(to: [f32; 2]) -> bool {
    let there = to.iter().all(|v| v.is_finite() && v.abs() < 20_000.0);
    if there {
        hook::leonida_race_point(to);
    }
    there
}

/// Whether the frames shown may be written to files (`LEONIDA_CAPTURE`, or a mod's screenshot in
/// a build that can take one): the invitation is not on them.
pub(crate) fn filmed() -> bool {
    static FILMED: OnceLock<bool> = OnceLock::new();
    *FILMED.get_or_init(|| std::env::var_os("LEONIDA_CAPTURE").is_some())
        || leonida_menu::knobs::screenshots_there()
}

/// What stands for an invitation where it may be kept: in a log, on a frame that is written.
const HIDDEN: &str = "***";

/// `invitation` as F1 shows it.
pub(crate) fn on_screen(invitation: &str) -> &str {
    if filmed() { HIDDEN } else { invitation }
}

/// The session in one line, as F1 shows it: "2 players · Free roam · code K7M-9P2-4HTQ-XB7P ·
/// 24 ms". Never for a log: [`for_log`].
pub fn status() -> String {
    status_with(|to| on_screen(&coop::leonida_invite_text(&to)).to_owned(), |s| s)
}

/// [`status`] without the invitation, nor the code or the address it begins with, nor anybody's name.
pub fn for_log() -> String {
    status_with(hide, numbered)
}

/// Its players by their number.
fn numbered(mut s: Shown) -> Shown {
    s.pings.iter_mut().enumerate().for_each(|(i, p)| p.0 = format!("player {}", i + 1));
    s
}

fn hide(_: String) -> String {
    HIDDEN.to_owned()
}

/// `invitation`: what stands for the one that begins with that code or that address.
fn status_with(invitation: impl Fn(String) -> String, players: impl Fn(Shown) -> Shown) -> String {
    if connecting() {
        return t("online.status.connecting").to_owned();
    }
    if !active() {
        return t("online.status.off").to_owned();
    }
    line(&players(shown(coop::status(), mode(), story_offered(), invitation)))
}

fn shown(
    s: coop::CoopStatus,
    mode: Option<Mode>,
    offered: Option<u8>,
    invitation: impl Fn(String) -> String,
) -> Shown {
    let said = |to: String| if to.is_empty() { to } else { invitation(to) };
    Shown {
        host: s.mode == coop::COOP_MODE_HOST,
        others: s.peer_count,
        mode,
        offered,
        code: said(s.room_code),
        code_works: !coop::leonida_relay_gone(),
        address: said(s.bind_display),
        rtt_ms: s.rtt_ms,
        pings: s.pings,
    }
}

/// What the status line says of a session.
struct Shown {
    host: bool,
    /// The other players.
    others: usize,
    mode: Option<Mode>,
    /// The story a guest is asked into.
    offered: Option<u8>,
    code: String,
    /// The relay that knows the code still answers.
    code_works: bool,
    address: String,
    rtt_ms: Option<u32>,
    /// A host's friends: the name of each, and how far they are.
    pings: Vec<(String, Option<u32>)>,
}

/// So many friends have each their own in the line.
const PINGS_IN_A_LINE: usize = 3;
/// And of their names so many letters.
const PING_NAME: usize = 12;

/// The farthest of those whose way is known, with their name.
pub(crate) fn farthest<'a>(all: impl Iterator<Item = (&'a str, Option<u32>)>) -> Option<String> {
    let (name, ms) = all.filter_map(|(name, ms)| Some((name, ms?))).max_by_key(|p| p.1)?;
    Some(format!("{} {ms} ms", printable(name, PING_NAME)))
}

fn line(s: &Shown) -> String {
    let mut parts = vec![match s.others {
        0 if s.host => t("online.status.alone").to_owned(),
        0 => t("online.status.waiting").to_owned(),
        n => format("online.status.players", &[&(n + 1)]),
    }];
    match (s.mode, s.offered) {
        (Some(mode), _) => parts.push(mode.text()),
        (None, Some(n)) => parts.push(format("online.status.offered", &[&Mode::Story(n).text()])),
        (None, None) => {}
    }
    if !s.code.is_empty() {
        let is = if s.code_works { "online.status.code" } else { "online.status.code_dead" };
        parts.push(format(is, &[&s.code]));
    } else if s.host && !s.address.is_empty() {
        parts.push(s.address.clone());
    }
    let each = |(name, ms): &(String, Option<u32>)| {
        let ms = ms.map_or("?".to_owned(), |ms| format!("{ms} ms"));
        format!("{} {ms}", printable(name, PING_NAME))
    };
    let ping = match s.pings.len() {
        2..=PINGS_IN_A_LINE => Some(s.pings.iter().map(each).collect::<Vec<_>>().join(", ")),
        n if n > PINGS_IN_A_LINE => farthest(s.pings.iter().map(|p| (p.0.as_str(), p.1))),
        _ => s.rtt_ms.filter(|_| s.others != 0).map(|ms| format!("{ms} ms")),
    };
    parts.extend(ping);
    parts.join(" · ")
}

/// What friends need to join, for the clipboard, the session's secret behind it: the room code
/// (after the address of the relay on this PC, when Menyoo's could not be reached), else this PC's
/// address. `None` for a guest of a direct session, with no session, or once the relay that knows
/// the code is gone.
pub fn invite() -> Option<String> {
    if !active() || coop::leonida_relay_gone() {
        return None;
    }
    let s = coop::status();
    let relay = s
        .embedded_relay_port
        .and_then(|port| Some(format!("{}:{port}", coop::best_shareable_ipv4()?)));
    let to = match (s.room_code.is_empty(), relay) {
        (false, Some(relay)) => format!("{relay} {}", s.room_code),
        (false, None) => s.room_code,
        (true, _) if s.mode == coop::COOP_MODE_HOST && !s.bind_display.is_empty() => s.bind_display,
        (true, _) => return None,
    };
    Some(coop::leonida_invite_text(&to))
}

/// Another player: the name, and whether they are in a vehicle.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub name: String,
    pub in_vehicle: bool,
}

/// The other players.
pub fn players() -> Vec<Player> {
    if !active() {
        return Vec::new();
    }
    coop::connected_peers()
        .into_iter()
        .map(|p| Player {
            name: printable(&p.name, NAME_MAX * 2),
            in_vehicle: p.in_vehicle,
        })
        .collect()
}

/// The chat's last lines, oldest first.
pub fn chat() -> Vec<String> {
    if !active() {
        return Vec::new();
    }
    let one = |m: coop::CoopChatMessage| printable(&format!("{}: {}", m.sender, m.text), 200);
    coop::recent_chat_history().into_iter().map(one).collect()
}

/// Says `text` to everyone in the session.
pub fn say(text: &str) -> bool {
    let text = printable(text, SAY_MAX);
    active() && !text.is_empty() && coop::send_chat(&text)
}

/// The most characters of a name and of a chat line (the engine's own limits).
pub const NAME_MAX: usize = 12;
pub const SAY_MAX: usize = 120;

/// `text` on one line: no control character, runs of spaces as one, `most` characters at most.
pub fn printable(text: &str, most: usize) -> String {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| w.chars().filter(|c| !c.is_control()).collect::<String>())
        .filter(|w| !w.is_empty())
        .collect();
    words
        .join(" ")
        .chars()
        .take(most)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// The UDP port of a direct session unless `online.ini` has another.
pub const PORT: u16 = leonida_mp::DEFAULT_COOP_PORT;

/// A port to host on: 1024 to 65535.
pub fn port(text: &str) -> Option<u16> {
    text.trim().parse().ok().filter(|p| *p >= 1024)
}

/// The invitation in `text`, tidied: the room code or the address with its secret behind it, or
/// without one, for a host that knows of none (Menyoo DX12, an older Mandy). `None` when there is
/// none, or only a part of one ([`is_cut`]).
pub fn join_text(text: &str) -> Option<String> {
    let (to, found) = invite::split(text);
    let to = join_place(&to)?;
    match found {
        Found::Whole(secret) => Some(invite::whole(&to, &secret)),
        Found::None => Some(to),
        Found::Cut => None,
    }
}

/// Whether `text` has a part of an invitation, not all of it.
pub fn is_cut(text: &str) -> bool {
    invite::split(text).1 == Found::Cut
}

/// The room code, address or invite in `text` as the engine takes it; `None` when there is none.
/// An address without a port is a direct session's ([`PORT`]).
fn join_place(text: &str) -> Option<String> {
    let text = text.trim();
    if let Ok(ip) = text
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
    {
        return Some(std::net::SocketAddr::new(ip, PORT).to_string());
    }
    if let Some(found) = coop::extract_strict_clipboard_join_hint(text) {
        return Some(found);
    }
    // A code typed without its dash, alone: in a longer text any six letters would pass for one.
    if text.is_empty() || text.contains(char::is_whitespace) || text.contains(['.', '/']) {
        return None;
    }
    match coop::parse_coop_join_input(text) {
        (None, Some(code), Some(password)) => Some(format!("{code}:{password}")),
        (None, Some(code), None) => Some(code),
        _ => None,
    }
}

/// The clipboard's text, and text put on it.
pub fn clipboard() -> Option<String> {
    coop::read_clipboard_text()
}

pub fn copy(text: &str) -> bool {
    coop::copy_text_to_clipboard(text)
}

pub mod together;

mod copies;

/// What the players make appear with the F4 menu, for the others to see (`leonida_coop::share`).
pub mod share {
    use super::attached;
    pub use leonida_coop::hook::ObjectSaid;
    use leonida_coop::{coop, guard, hook, share};

    /// Whether a session is on, so that what this player makes appear is to be told. Lock-free.
    pub fn on() -> bool {
        attached() && coop::is_active()
    }

    /// The vehicle the title keeps as its spawn's last one, 0 for none; on the title's thread, before
    /// [`super::step`].
    pub fn own_vehicle(entity: usize) {
        hook::leonida_own_vehicle(entity as u64);
    }

    /// The people and animals the player made appear, by their addresses; as [`own_vehicle`].
    pub fn own_people(people: &[usize]) {
        hook::leonida_own_people(people);
    }

    /// The player has the title make an explosion at `at`, right after this: theirs, for the others, though the title
    /// notes nobody as who made it.
    pub fn makes_an_explosion(at: [f32; 3]) {
        if on() {
            hook::leonida_asks_for_a_blast(at);
        }
    }

    /// Whether this player sees what the others make appear.
    pub fn sees() -> bool {
        share::sees()
    }

    /// Takes effect at once, in a session too: turned off, what is there of the others' goes.
    pub fn set_sees(on: bool) {
        share::set_sees(on);
    }

    /// Whether this player shares everything (`leonida_coop::guard`): the host's scenes and camera in a story, the
    /// radio of the car they ride in, shared stars, being taken to the host, effects, hits on what is in their world.
    pub fn everything() -> bool {
        guard::everything()
    }

    /// Takes effect at once, in a session too: turned off, what came of it is given back, the others' things go, and a
    /// guest is out of the shooting between players again.
    pub fn set_everything(on: bool) {
        guard::set_everything(on);
        set_sees(on);
        if !on && self::on() && !coop::is_world_sync_authority() {
            coop::set_passive_mode(true);
        }
    }

    /// Another of the closest object in front of the player, for all to see; [`object_said`] tells how that went.
    pub fn copy_object() {
        hook::leonida_ask_object(hook::ObjectAsk::Copy);
    }

    /// Takes away the last object placed, or all of them. They go with the session anyway.
    pub fn take_objects(all: bool) {
        hook::leonida_ask_object(if all { hook::ObjectAsk::Clear } else { hook::ObjectAsk::TakeBack });
    }

    /// A weapon that left this player's hand, for which [`weapon_gone`] is to be told whether they still carry it.
    pub fn weapon_put_away() -> Option<u32> {
        hook::leonida_weapon_put_away()
    }

    /// `gone`: it lies on the ground, for the others to see and take.
    pub fn weapon_gone(weapon: u32, gone: bool) {
        hook::leonida_weapon_gone(weapon, gone);
    }

    pub fn object_said() -> Option<ObjectSaid> {
        hook::leonida_object_said()
    }

    /// For tests, `share` and what follows it: nothing (what is shared, in one line: how many things the others said,
    /// how many of them are here, how many wait to go, how many this player says), `:see:<0 or 1>`, `:all:<0 or 1>`, or in a session
    /// `:object:<copy, undo or clear>` and `:door` (the free door nearest to the player is pushed; the log says which, and
    /// whether it moved).
    pub fn asked(what: &str) -> Result<String, String> {
        match what.split(':').collect::<Vec<_>>()[..] {
            ["share"] => {}
            ["share", "see", n @ ("0" | "1")] => set_sees(n == "1"),
            ["share", "all", n @ ("0" | "1")] => set_everything(n == "1"),
            ["share", "object", "copy"] if on() => copy_object(),
            ["share", "object", n @ ("undo" | "clear")] if on() => take_objects(n == "clear"),
            ["share", "door"] if on() => hook::leonida_push_a_door(),
            _ => {
                return Err(format!(
                    "{what}: not share, share:see:<0 or 1>, share:all:<0 or 1> or, in a session, share:object:<copy, undo or \
                     clear>, share:door"
                ));
            }
        }
        Ok(hook::leonida_share_line())
    }
}

/// The session's characters (the other players', the passers-by) are made one per update by the application, with
/// the title's own asynchronous creation, from the queue the engine fills (`leonida_coop::creation`). The
/// application asks for the next one here at each update of the title, after the session's step, and tells how it went.
pub mod creation {
    pub use leonida_coop::creation::Order;

    use super::{attached, hook};

    /// The next character to make, the players' first; at most one in an update.
    pub fn next() -> Option<Order> {
        if !attached() {
            return None;
        }
        hook::leonida_creation_next()
    }

    /// The title took the asking for the character of `key`, with this id.
    pub fn asked(key: u64, id: i32) {
        leonida_coop::creation::asked(key, id);
    }

    /// The title's queue is full for now: the order waits for the next update.
    pub fn requeue(key: u64) {
        leonida_coop::creation::requeue(key);
    }

    /// The title cannot make it: the order is left alone for a while.
    pub fn refuse(key: u64) {
        leonida_coop::creation::refuse(key);
    }

    /// The title made what was asked as `id`.
    pub fn made(id: i32, entity: usize) {
        leonida_coop::creation::made(id, entity as u64);
    }

    /// The title gave up what was asked as `id`.
    pub fn ended(id: i32) {
        leonida_coop::creation::ended(id);
    }

    /// Whether a character is waiting to be made, or being made. Lock-free.
    pub fn waiting() -> bool {
        attached() && leonida_coop::creation::busy()
    }

    /// Whether an order waits for its turn to be asked of the title. Lock-free.
    pub fn queued() -> bool {
        attached() && leonida_coop::creation::queued()
    }

    /// Whether nothing was asked of the title in this update yet, by the session or the NPC page.
    pub fn slot_free(frame: u64) -> bool {
        leonida_coop::creation::BUDGET.free(frame)
    }

    /// Something was asked of the title in this update.
    pub fn claim_slot(frame: u64) {
        leonida_coop::creation::BUDGET.claim(frame);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;

    use super::*;

    /// How many steps came to what they say, and which of them fails there (0: none).
    static SAID: AtomicU32 = AtomicU32::new(0);
    static FAILS_AT: AtomicU32 = AtomicU32::new(0);

    #[test]
    fn a_goodbye_that_takes_too_long_holds_nobody_up() {
        assert!(in_time(Duration::from_secs(10), || ()));
        let from = Instant::now();
        assert!(!in_time(Duration::from_millis(30), || std::thread::sleep(Duration::from_secs(3))));
        assert!(from.elapsed() < Duration::from_secs(2));
    }

    pub(super) fn a_step_says() {
        let nth = SAID.fetch_add(1, Ordering::SeqCst) + 1;
        assert_ne!(nth, FAILS_AT.load(Ordering::SeqCst), "this message fails");
    }

    /// In a process of its own ([`a_message_that_fails_does_not_hold_the_session`]): the marks of a session are all tests'.
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_a_message_that_fails_does_not_hold_the_session() {
        ATTACHED.store(true, Ordering::SeqCst);
        // (Something of a session is left to do; the engine has no title here to do it in.)
        coop::queue_pending_despawns(vec![]);
        assert!(wants_step());
        FAILS_AT.store(2, Ordering::SeqCst);
        let ends_well = [1, 2, 3, 4].map(|_| catch_unwind(step).is_ok());
        assert_eq!((SAID.load(Ordering::SeqCst), ends_well), (4, [true; 4]), "the steps after it are taken, and our caller lives");
        assert!(!BROKEN.load(Ordering::SeqCst), "the session goes on");
    }

    #[test]
    fn a_message_that_fails_does_not_hold_the_session() {
        let run = std::process::Command::new(std::env::current_exe().expect("this test"))
            .args(["--exact", "--ignored", "online::tests::alone_a_message_that_fails_does_not_hold_the_session"])
            .output()
            .expect("run");
        let (said, why) = (String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
        assert!(run.status.success() && said.contains("1 passed"), "{said}{why}");
    }

    #[test]
    fn the_switch_is_on_unless_told_off() {
        assert!(enabled_with(None) && enabled_with(Some("1")) && enabled_with(Some("")));
        assert!(
            !enabled_with(Some("0")) && !enabled_with(Some(" 0 ")) && !enabled_with(Some("OFF"))
        );
    }

    #[test]
    fn the_story_is_open_unless_it_is_turned_off() {
        assert!(story_open_with(None) && !story_open_with(Some("0")) && story_open_with(Some("1")));
        let rules = |mode, players| Rules { mode, players, shoot: true, ..Rules::default() }.for_engine();
        let story = rules(Mode::Story(2), 8).story;
        assert_eq!(story, story_open().then_some(2), "closed, it is hosted as free roam");
        assert_eq!(rules(Mode::Free, 1).players, PLAYERS_LEAST);
        assert_eq!(rules(Mode::Free, 99).players, PLAYERS_MOST);
        let all = coop::HostRules { story: None, players: 8, shoot: false, stars: false, streets: true, world: true };
        assert_eq!(Rules::default().for_engine(), all);
    }

    /// Without a session no rule can be set and no race asked for.
    #[test]
    fn no_rule_acts_without_a_session() {
        set_shooting(true);
        set_streets(false);
        set_world(false);
        together::share_stars(true);
        assert!(streets_chosen() && coop::effective_sync_world() && !coop::shared_wanted_enabled());
        set_untouched(true);
        race(true);
        race(false);
        assert!(!hosting() && !shooting() && !untouched() && !racing() && !accept_story());
        assert!(mode().is_none() && story_offered().is_none());
        assert!(!coop::friendly_fire_enabled() && !coop::passive_mode_enabled());
        assert!(!share::on() && share::sees(), "alone nothing is shared");
        assert_eq!(share::asked("share").as_deref(), Ok("others: 0 said, 0 here, 0 to go; own: 0"));
        assert!(share::asked("share:see:2").is_err() && share::asked("share:give").is_err());
        assert!(share::asked("share:door").is_err(), "there is no session");
        // F1's « Share everything » is the engine's, with the others' things.
        assert!(shares_everything(), "on by itself");
        set_share_everything(false);
        assert!(!share::everything() && !share::sees() && !shares_everything());
        assert!(!coop::proximity_traffic_sync_enabled(), "the host's streets are not everybody's either");
        assert!(!coop::passive_mode_enabled(), "no session, nobody to stay out of the way of");
        set_share_everything(true);
        assert!(share::everything() && share::sees());
        assert_eq!(coop::proximity_traffic_sync_enabled(), shares_traffic(true));
        assert!(hook::leonida_race_said().is_none() && !wants_step());
    }

    /// Alone, the engine is given nothing: nothing to step, no pad kept, no session, and none of
    /// the calls the menu makes attaches it.
    #[test]
    fn nothing_is_attached_until_a_session_is_asked_for() {
        assert!(!wants_step());
        step();
        pad(0xFFFF, 1.0, 1.0);
        assert_eq!(BRIDGE.pad_buttons.load(Ordering::Relaxed), 0);
        assert_eq!(status(), t("online.status.off"));
        assert!(players().is_empty() && chat().is_empty() && invite().is_none() && !say("x"));
        leave();
        assert!(!attached() && !HOOKED.load(Ordering::Relaxed));
        assert!(!hook::is_installed() && hook::leonida_attached().is_none());
    }

    /// The table is this title's by its build and by the call at the place it names, and reading it attaches nothing: cash
    /// is asked for with it by who plays alone.
    #[test]
    fn the_table_is_read_for_its_own_title_and_attaches_nothing() {
        let table = RvaTable::leonida_embedded();
        let (site, target) = (table.main_tick_callsite as usize, table.main_tick_orig_target as i64);
        let mut image = vec![0u8; site + 5];
        let title = |image: &[u8], known| Title {
            base: image.as_ptr() as usize,
            size: image.len(),
            known,
            gets_into: || None,
            gets_out: || false,
            lamps: |_| None,
            set_lamps: |_, _| {},
            hook: Box::new(|| panic!("hooked")),
        };
        assert!(table_of(&title(&image, true)).is_none(), "another build");
        image[site] = 0xE8;
        image[site + 1..].copy_from_slice(&((target - site as i64 - 5) as i32).to_le_bytes());
        assert!(table_of(&title(&image, true)).is_some_and(|t| t.cash_pocket_slot != 0 && t.currency_cash_hash != 0));
        assert!(table_of(&title(&image, false)).is_none() && table_of(&title(&image[..site], true)).is_none());
        assert!(!attached() && !hook::is_installed() && hook::leonida_attached().is_none());
    }

    /// The call the title is known by may go to a hook of ours by then (the distant street lamps' does): it is still this title. One that somebody else
    /// changed is not.
    #[test]
    fn the_title_is_known_where_a_repair_has_taken_the_call() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        extern "system" fn ours() {}
        let table = RvaTable::leonida_embedded();
        let (site, target) = (table.main_tick_callsite as usize, table.main_tick_orig_target as i64);
        let size = site + 5;
        // SAFETY: new memory, written within its size; nothing runs in it.
        unsafe {
            let base = VirtualAlloc(std::ptr::null(), size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE).cast::<u8>();
            assert!(!base.is_null());
            let title = Title {
                base: base as usize,
                size,
                known: true,
                gets_into: || None,
                gets_out: || false,
                lamps: |_| None,
                set_lamps: |_, _| {},
                hook: Box::new(|| panic!("hooked")),
            };
            let at = base.add(site).cast::<[u8; 5]>();
            let mut call = [0xE8u8; 5];
            call[1..].copy_from_slice(&((target - site as i64 - 5) as i32).to_le_bytes());
            at.write_unaligned([0xE8, 1, 0, 0, 0]);
            assert!(table_of(&title).is_none(), "another call");
            at.write_unaligned(call);
            leonida_loader::call_site(at as usize, &call, ours as *const () as usize).expect("ours");
            assert_ne!(at.read_unaligned(), call, "it goes to ours now");
            assert!(table_of(&title).is_some(), "and the title is known as before");
            VirtualFree(base.cast(), 0, MEM_RELEASE);
        }
    }

    /// This process's sockets, as Windows lists them: UDP, and TCP in any state.
    fn sockets() -> usize {
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            GetExtendedTcpTable, GetExtendedUdpTable, TCP_TABLE_OWNER_PID_ALL,
            UDP_TABLE_OWNER_PID,
        };
        use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
        // Of each table: whether it is TCP's, the family, and a row's length and place of the PID,
        // in 32-bit words (MIB_UDPROW_OWNER_PID, MIB_UDP6ROW_, MIB_TCPROW_ and MIB_TCP6ROW_).
        let tables = [
            (false, AF_INET, 3, 2),
            (false, AF_INET6, 7, 6),
            (true, AF_INET, 6, 5),
            (true, AF_INET6, 14, 13),
        ];
        let mut mine = 0;
        for (tcp, family, row, pid) in tables {
            let mut table = vec![0u32; 1 << 18];
            let mut size = (table.len() * 4) as u32;
            let (at, family) = (table.as_mut_ptr().cast(), u32::from(family));
            // SAFETY: fills the buffer, whose size it is told.
            let failed = unsafe {
                if tcp {
                    GetExtendedTcpTable(at, &mut size, 0, family, TCP_TABLE_OWNER_PID_ALL, 0)
                } else {
                    GetExtendedUdpTable(at, &mut size, 0, family, UDP_TABLE_OWNER_PID, 0)
                }
            };
            assert_eq!(failed, 0);
            let rows = table[1..].chunks_exact(row).take(table[0] as usize);
            mine += rows.filter(|r| r[pid] == std::process::id()).count();
        }
        mine
    }

    /// Where this process's UDP sockets listen.
    fn listens_at() -> Vec<std::net::IpAddr> {
        use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedUdpTable, UDP_TABLE_OWNER_PID};
        use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
        let mut all = Vec::new();
        for (family, row, pid) in [(AF_INET, 3, 2), (AF_INET6, 7, 6)] {
            let mut table = vec![0u32; 1 << 18];
            let mut size = (table.len() * 4) as u32;
            // SAFETY: fills the buffer, whose size it is told.
            let failed = unsafe { GetExtendedUdpTable(table.as_mut_ptr().cast(), &mut size, 0, family.into(), UDP_TABLE_OWNER_PID, 0) };
            assert_eq!(failed, 0);
            // (The address comes first in a row, in the network's order.)
            let mine = table[1..].chunks_exact(row).take(table[0] as usize).filter(|r| r[pid] == std::process::id());
            all.extend(mine.map(|r| match row {
                3 => std::net::IpAddr::from(r[0].to_ne_bytes()),
                _ => std::net::IpAddr::from(<[u8; 16]>::try_from([r[0], r[1], r[2], r[3]].map(u32::to_ne_bytes).concat()).unwrap()),
            }));
        }
        all
    }

    /// In a process of its own ([`the_sessions_of_the_tests_are_heard_on_this_pc_alone`]).
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_the_sessions_of_the_tests_are_heard_on_this_pc_alone() {
        assert!(!coop::leonida_is_on_this_pc(), "the engine as a game has it");
        // (There is no title in a test: nothing is opened, and the engine stays here from now on.)
        assert_eq!(go(Path::new("settings.ini"), Ask::HostDirect(0), "Me", Rules::default()), Ok(()));
        while connecting() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(coop::leonida_is_on_this_pc() && listens_at().is_empty());
        let here = |what: &str| {
            let all = listens_at();
            assert!(!all.is_empty() && all.iter().all(std::net::IpAddr::is_loopback), "{what}: {all:?}");
        };
        coop::host_lobby(0, "Me").expect("host");
        here("a host");
        let _ = coop::tick_network_and_peers(&coop::LocalCoopFrame::default());
        std::thread::sleep(Duration::from_millis(300));
        here("a host a while later");
        leave();
        for at in ["127.0.0.1:9", "[::1]:9"] {
            coop::join_lobby(at, "Me").expect("join");
            let _ = coop::tick_network_and_peers(&coop::LocalCoopFrame::default());
            here(at);
            leave();
        }
    }

    #[test]
    fn the_sessions_of_the_tests_are_heard_on_this_pc_alone() {
        let this = std::env::current_exe().expect("this test");
        let run = std::process::Command::new(this)
            .args(["--exact", "--ignored"])
            .arg("online::tests::alone_the_sessions_of_the_tests_are_heard_on_this_pc_alone")
            .output()
            .expect("run");
        let (said, why) = (String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
        assert!(run.status.success() && said.contains("1 passed"), "{said}{why}");
    }

    /// In a process of its own ([`no_socket_is_open_before_a_session_is_asked_for`]): the other
    /// tests open sockets.
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_no_call_of_the_menu_opens_a_socket() {
        assert_eq!(sockets(), 0);
        provide(Title {
            base: 0x1_0000,
            size: 0,
            known: false,
            gets_into: || None,
            gets_out: || false,
            lamps: |_| None,
            set_lamps: |_, _| {},
            hook: Box::new(|| Err("not in a test".into())),
        });
        allow_port_mapping(true);
        for _ in 0..50 {
            let _ = (status(), note(), players(), chat(), invite(), left_out(), wants_step());
            let _ = (active(), connecting(), join_text("192.168.1.20"), say("x"));
            step();
            pad(0xFFFF, 1.0, 1.0);
        }
        leave();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(sockets(), 0, "a socket before a session was asked for");
        assert!(!attached());
        // And the count does see one.
        let _udp = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind");
        let _tcp = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        assert_eq!(sockets(), 2);
    }

    #[test]
    fn no_socket_is_open_before_a_session_is_asked_for() {
        let this = std::env::current_exe().expect("this test");
        let run = std::process::Command::new(this)
            .args(["--exact", "--ignored"])
            .arg("online::tests::alone_no_call_of_the_menu_opens_a_socket")
            .output()
            .expect("run");
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && said.contains("1 passed"), "{said}");
    }

    /// In a process of its own ([`an_invitation_typed_does_not_end_a_session_with_its_host_in_it`]): a pretend host who talks,
    /// falls silent and starts again, a title that has nothing where the engine looks, and its updates.
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_only_a_session_without_its_host_is_left_for_another() {
        coop::leonida_stay_on_this_pc();
        use leonida_mp::{CoopStatePacket, FLAG_IS_HOST, PKT_STATE};
        use std::sync::atomic::AtomicU32;
        /// Who hosts there; 0: nobody.
        static HOST: AtomicU32 = AtomicU32::new(1);
        let there = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind");
        there.set_read_timeout(Some(Duration::from_millis(10))).unwrap();
        let at = there.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let (mut buf, mut seq) = ([0u8; 2048], 0u16);
            while let Ok((_, from)) = there.recv_from(&mut buf).or_else(|e| match e.kind() {
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::ConnectionReset => Ok((0, "127.0.0.1:9".parse().unwrap())),
                _ => Err(e),
            }) {
                let id = HOST.load(Ordering::Acquire);
                if id != 0 && from.port() != 9 {
                    seq = seq.wrapping_add(1);
                    let state = CoopStatePacket {
                        kind: PKT_STATE,
                        peer_id: id,
                        name: "Host".into(),
                        flags: FLAG_IS_HOST,
                        pos: [100.0, 205.0, 10.0],
                        health_pct: 100,
                        seq,
                        ..CoopStatePacket::default()
                    };
                    let _ = there.send_to(&state.encode(), from);
                }
            }
        });
        let nothing: &'static [u64] = Box::leak(vec![0u64; 0x4000].into_boxed_slice());
        let base = nothing.as_ptr() as usize;
        provide(Title {
            base,
            size: 0,
            known: true,
            gets_into: || None,
            gets_out: || false,
            lamps: |_| None,
            set_lamps: |_, _| {},
            hook: Box::new(|| Ok(())),
        });
        hook::leonida_attach(base as u64, RvaTable::default());
        ATTACHED.store(true, Ordering::Release);
        let folder = std::env::temp_dir().join(format!("leonida-join-{}", std::process::id()));
        let settings = folder.join("settings.ini");
        let ask = |to: &str| go(&settings, Ask::Join(to.to_owned()), "Me", Rules::default());
        let me = coop::LocalCoopFrame { pos: [100.0, 200.0, 10.0], health_pct: 100, ..coop::LocalCoopFrame::default() };
        let update = || {
            let _ = coop::tick_network_and_peers(&me);
            step();
            std::thread::sleep(Duration::from_millis(5));
        };
        // Updates until that is so.
        let until = |what: &str, is: &dyn Fn() -> bool| {
            let since = Instant::now();
            while !is() {
                assert!(since.elapsed() < Duration::from_secs(8), "{what}: {}", note());
                update();
            }
            since.elapsed()
        };
        let heard = || active() && !connecting() && !coop::leonida_host_is_silent();
        assert_eq!(ask(&at), Ok(()));
        until("they are in", &heard);
        let first = coop::local_peer_id();
        // The host is there: a code that is typed is refused, and nothing is lost.
        assert_eq!(ask(&at), Err(t("online.err.already").to_owned()), "a session with its host in it");
        until("they still are", &heard);
        assert_eq!(coop::local_peer_id(), first);
        // The host's game is closed and starts again, and the guest types the new invitation meanwhile.
        HOST.store(0, Ordering::Release);
        until("nothing is heard", &coop::leonida_host_is_silent);
        assert!(active(), "the session waits for its host");
        assert_eq!(ask(&at), Ok(()), "a session whose host is gone");
        HOST.store(2, Ordering::Release);
        let took = until("they are in the new one", &heard);
        assert!(coop::local_peer_id() != first && took < LAST_ONE_ENDS_WITHIN, "{took:?}");
        assert_eq!(note(), t("online.no_saves"), "nothing of a refusal, or of a session that is over");
        // The title loads, and no update comes by: that is not waited for for ever, and what is owed is not forgotten.
        HOST.store(0, Ordering::Release);
        until("nothing is heard again", &coop::leonida_host_is_silent);
        assert_eq!(ask(&at), Ok(()));
        let since = Instant::now();
        while connecting() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!((LAST_ONE_ENDS_WITHIN..Duration::from_secs(6)).contains(&since.elapsed()), "{:?}", since.elapsed());
        assert!(active() && coop::leonida_end_waits());
        step();
        assert!(!coop::leonida_end_waits());
        // What is typed is no address: the session whose host is gone is over all the same, and given back.
        assert_eq!(ask("not one"), Ok(()));
        until("it is told", &|| !connecting());
        assert!(!active() && !note().is_empty());
        until("all is given back", &|| !coop::leonida_end_waits());
        // This player's own session is not ended by what they type.
        coop::host_lobby(0, "Me").expect("host");
        assert_eq!(ask(&at), Err(t("online.err.already").to_owned()), "their own");
        assert!(hosting());
        leave();
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn an_invitation_typed_does_not_end_a_session_with_its_host_in_it() {
        let this = std::env::current_exe().expect("this test");
        let run = std::process::Command::new(this)
            .args(["--exact", "--ignored"])
            .arg("online::tests::alone_only_a_session_without_its_host_is_left_for_another")
            .output()
            .expect("run");
        let (said, why) = (String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
        assert!(run.status.success() && said.contains("1 passed"), "{said}{why}");
    }

    #[test]
    fn without_a_title_or_with_another_build_a_session_is_refused() {
        let at = Path::new("settings.ini");
        assert_eq!(attach(at), Err(t("online.err.no_game").to_owned()));
        assert!(!attached());
    }

    #[test]
    fn a_join_text_is_a_code_an_address_or_an_invite() {
        let is =
            |text: &str, want: &str| assert_eq!(join_text(text).as_deref(), Some(want), "{text}");
        is("K7M-9P2", "K7M-9P2");
        is(" k7m9p2 ", "K7M-9P2");
        is("K7M-9P2:secret", "K7M-9P2:secret");
        is("192.168.1.20", "192.168.1.20:7788");
        is("192.168.1.20:9000", "192.168.1.20:9000");
        is("[2001:db8::1]", "[2001:db8::1]:7788");
        is("2001:db8::1", "[2001:db8::1]:7788");
        is(
            "Join me! 192.168.1.40:27019 K7M-9P2",
            "192.168.1.40:27019 K7M-9P2",
        );
        // Whole ones.
        is("K7M-9P2-4HTQ-XB7P", "K7M-9P2-4HTQ-XB7P");
        is(" k7m9p24htqxb7p ", "K7M-9P2-4HTQ-XB7P");
        is("k7m 9p2 4htq xb7p", "K7M-9P2-4HTQ-XB7P");
        is("Viens ! K7M-9P2-4HTQ-XB7P", "K7M-9P2-4HTQ-XB7P");
        is("192.168.1.20#4htq-xb7p", "192.168.1.20:7788#4HTQ-XB7P");
        is("192.168.1.20:9000#4HTQXB7P", "192.168.1.20:9000#4HTQ-XB7P");
        is("[2001:db8::1]:7788#4HTQ-XB7P", "[2001:db8::1]:7788#4HTQ-XB7P");
        is("192.168.1.40:27019 K7M-9P2-4HTQ-XB7P", "192.168.1.40:27019 K7M-9P2-4HTQ-XB7P");
        for cut in ["K7M-9P2-4HTQ", "192.168.1.20:7788#4HTQ", "k7m9p24htqxb7"] {
            assert!(join_text(cut).is_none() && is_cut(cut), "{cut}");
        }
        assert!(!is_cut("K7M-9P2") && !is_cut("192.168.1.20:7788") && !is_cut("hello there"));
        for text in [
            "",
            "   ",
            "hello there",
            "https://example.com/K7M9P2",
            "example.com",
            "192.168.1.300",
            "a.b:0",
        ] {
            assert_eq!(join_text(text), None, "{text}");
        }
    }

    #[test]
    fn a_port_is_a_number_a_program_may_take() {
        assert_eq!(port(" 9000 "), Some(9000));
        assert_eq!((port("1024"), port("65535")), (Some(1024), Some(65535)));
        for text in ["", "0", "80", "1023", "65536", "-1", "x"] {
            assert_eq!(port(text), None, "{text}");
        }
    }

    #[test]
    fn a_text_is_kept_on_one_line_and_short() {
        assert_eq!(
            printable("  Tony\r\n the\t\u{7}great ", 40),
            "Tony the great"
        );
        assert_eq!(printable("abcdefghijklmnop", NAME_MAX), "abcdefghijkl");
        assert_eq!(
            printable("ééééééééééééé", NAME_MAX).chars().count(),
            NAME_MAX
        );
        assert_eq!(printable("\u{7}\n", 5), "");
    }

    #[test]
    fn the_status_is_one_plain_line() {
        let s = |host, others, code: &str, address: &str, rtt_ms| {
            line(&Shown {
                host,
                others,
                mode: Some(if host { Mode::Free } else { Mode::Story(4) }),
                offered: None,
                code: code.into(),
                code_works: true,
                address: address.into(),
                rtt_ms,
                pings: Vec::new(),
            })
        };
        let players = format("online.status.players", &[&2]);
        let code = format("online.status.code", &[&"K7M-9P2"]);
        assert_eq!(
            s(true, 1, "K7M-9P2", "", Some(24)),
            format!("{players} · {} · {code} · 24 ms", t("online.mode.free"))
        );
        assert_eq!(
            s(true, 0, "", "192.168.1.20:7788", None),
            format!("{} · {} · 192.168.1.20:7788", t("online.status.alone"), t("online.mode.free"))
        );
        // A guest: the address is this PC's own end, of no use to anyone.
        assert_eq!(
            s(false, 0, "", "Client :50000", Some(3)),
            format!("{} · {}", t("online.status.waiting"), format("online.mode.story", &[&4]))
        );
        // At the door: what the host plays, before it is played.
        let offered = Shown {
            host: false,
            others: 1,
            mode: None,
            offered: Some(2),
            code: String::new(),
            code_works: true,
            address: String::new(),
            rtt_ms: None,
            pings: Vec::new(),
        };
        // A host with friends: each is as far as they are, one with an older game is not known; and of many the farthest.
        let pings = |all: &[(&str, Option<u32>)]| {
            let said = Shown {
                host: true,
                others: all.len(),
                mode: Some(Mode::Free),
                offered: None,
                code: String::new(),
                code_works: true,
                address: String::new(),
                rtt_ms: Some(95),
                pings: all.iter().map(|p| (p.0.to_owned(), p.1)).collect(),
            };
            line(&said).rsplit(" · ").next().unwrap().to_owned()
        };
        assert_eq!(pings(&[("Ada", Some(95))]), "95 ms");
        assert_eq!(pings(&[("Ada", Some(40)), ("Boris", None)]), "Ada 40 ms, Boris ?");
        assert_eq!(pings(&[("A", Some(40)), ("B", None), ("Chloe", Some(95)), ("D", Some(9))]), "Chloe 95 ms");
        // Nobody can join by a code whose relay is gone.
        let dead = Shown { host: true, others: 0, mode: Some(Mode::Free), offered: None, code: "K7M-9P2".into(), code_works: false, address: String::new(), rtt_ms: None, pings: Vec::new() };
        assert!(line(&dead).ends_with(&format("online.status.code_dead", &[&"K7M-9P2"])));
        assert!(!line(&dead).ends_with(&code));
        let story = format("online.mode.story", &[&2]);
        assert!(line(&offered).ends_with(&format("online.status.offered", &[&story])));
    }

    /// The chat of an older player takes 120 bytes, and cuts the rest.
    #[test]
    fn an_older_player_is_told_whole_sentences_in_every_language() {
        let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let mut all = 0;
        for file in std::fs::read_dir(locales).expect("the languages").flatten() {
            let text = std::fs::read_to_string(file.path()).expect("a catalog");
            let after = text.split("\"online.invite_old\": \"").nth(1).expect("told in each");
            let said = in_both(after.split('"').next().unwrap(), "Copy the whole invite (Mandy 2.2.0+)");
            assert!(said.len() <= 120, "{} bytes: {said}", said.len());
            all += 1;
        }
        assert!(all >= 11);
        assert!(words_for_older().ends_with("Copy the whole invite (Mandy 2.2.0+)"));
    }

    /// The code, the address and the secret are for the screen and the clipboard.
    #[test]
    fn nothing_of_an_invitation_is_in_what_a_log_is_given() {
        let session = |code: &str, address: &str| coop::CoopStatus {
            mode: coop::COOP_MODE_HOST,
            room_code: code.into(),
            bind_display: address.into(),
            relay_addr: "192.168.1.40:27019".into(),
            remote_addr: "K7M-9P2".into(),
            ..Default::default()
        };
        let whole = |to: String| invite::whole(&to, &invite::Secret::parse("4HTQ-XB7P").unwrap());
        for (code, address, all) in [
            ("K7M-9P2", "192.168.1.20:7788", "K7M-9P2-4HTQ-XB7P"),
            ("", "192.168.1.20:7788", "192.168.1.20:7788#4HTQ-XB7P"),
        ] {
            let said = line(&shown(session(code, address), None, None, whole));
            assert!(said.contains(all), "{said}");
            let said = line(&shown(session(code, address), None, None, hide));
            assert!(said.contains(HIDDEN), "{said}");
            for part in ["K7M", "4HTQ", "XB7P", "192.168"] {
                assert!(!said.contains(part), "{said}");
            }
        }
        let friends = coop::CoopStatus {
            peer_count: 2,
            pings: vec![("Ada".into(), Some(40)), ("Boris".into(), None)],
            ..session("", "")
        };
        let said = line(&numbered(shown(friends, None, None, hide)));
        assert!(said.ends_with("player 1 40 ms, player 2 ?"), "{said}");
        assert_eq!(for_log(), t("online.status.off"));
        assert_eq!(on_screen("K7M-9P2-4HTQ-XB7P"), if filmed() { HIDDEN } else { "K7M-9P2-4HTQ-XB7P" });
    }

    #[test]
    fn the_usual_reasons_are_said_plainly() {
        assert_eq!(
            plain("Room not found / expired — check 6-char code & host"),
            t("online.err.no_room")
        );
        assert_eq!(
            plain("UDP port 27019 timed out on relay (check firewall/NAT)"),
            t("online.err.no_answer")
        );
        assert_eq!(plain(""), t("online.err.no_answer"));
        assert_eq!(plain("You were kicked by the lobby host"), t("online.err.sent_away"));
        assert_eq!(plain("Relay room limit reached"), t("online.err.busy"));
        assert_eq!(plain("Something new"), t("online.err.other"), "its English is for the log");
    }
}
