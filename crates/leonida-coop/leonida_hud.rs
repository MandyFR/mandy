// What Leonida's own display over the game needs of a session: included into `coop.rs` so it can
// read it. Written for Leonida. The engine's own marks (`CoopNametag`...) are laid out for a
// 1920 x 1080 picture and carry its badges; this is the players and the camera as they are, for
// whoever draws them to place.

/// Where the title's camera is and looks: axes of length one, and the vertical field of view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudCamera {
    pub pos: [f32; 3],
    pub right: [f32; 3],
    pub fwd: [f32; 3],
    pub up: [f32; 3],
    pub vfov_deg: f32,
}

/// Another player.
#[derive(Clone, Debug, PartialEq)]
pub struct HudPlayer {
    pub id: u32,
    /// As the player sent it, cut by the engine: to be shown, never read.
    pub name: String,
    /// Above the head, in the world; none until the player's place is known.
    pub head: Option<[f32; 3]>,
    pub health_pct: u8,
    pub dead: bool,
    /// How long nothing has come from them, in ms.
    pub silent_ms: u32,
    /// How long a word takes to them and back, if that is known.
    pub rtt_ms: Option<u32>,
}

/// A chat line. `number` grows by one a line, over the whole run.
#[derive(Clone, Debug, PartialEq)]
pub struct HudChat {
    pub number: u64,
    pub sender: String,
    pub text: String,
}

/// Where a race stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HudRacePhase {
    Countdown { left_ms: u32 },
    /// Since the start.
    Live { ms: u32 },
    /// Everybody arrived, or the time for the last ones is up.
    Over,
}

/// One of a race, this player among them.
#[derive(Clone, Debug, PartialEq)]
pub struct HudRacer {
    pub name: String,
    pub own: bool,
    /// The time, once arrived.
    pub done_ms: Option<u32>,
    pub metres: f32,
}

/// The race on, as far as this player's game knows.
#[derive(Clone, Debug, PartialEq)]
pub struct HudRace {
    pub phase: HudRacePhase,
    pub finish: [f32; 3],
    /// The first one first; none before the start.
    pub rows: Vec<HudRacer>,
}

/// The session as it was at the title's last update.
#[derive(Clone, Debug)]
pub struct HudView {
    /// When it was taken: old while the title does not update (it loads).
    pub at: Instant,
    pub host: bool,
    /// This player's own name.
    pub own_name: String,
    pub rtt_ms: Option<u32>,
    pub camera: Option<HudCamera>,
    pub players: Vec<HudPlayer>,
    /// The last lines, oldest first.
    pub chat: Vec<HudChat>,
    /// Whether the players may shoot each other, as the host has it.
    pub shoot: bool,
    pub race: Option<HudRace>,
}

static HUD_VIEW: Mutex<Option<Arc<HudView>>> = Mutex::new(None);
static CHAT_NUMBER: AtomicU64 = AtomicU64::new(0);

fn next_chat_number() -> u64 {
    CHAT_NUMBER.fetch_add(1, Ordering::Relaxed) + 1
}

/// The session as the title's last update left it; none without one. Never waits for the
/// session's own lock.
pub fn hud_view() -> Option<Arc<HudView>> {
    if !is_active() {
        return None;
    }
    HUD_VIEW.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn publish_hud_view(rt: &CoopRuntime, now_ms: u64) {
    let view = (rt.mode != COOP_MODE_OFF).then(|| Arc::new(hud_view_of(rt, now_ms)));
    *HUD_VIEW.lock().unwrap_or_else(|e| e.into_inner()) = view;
}

fn hud_view_of(rt: &CoopRuntime, now_ms: u64) -> HudView {
    let camera = COOP_CAM_CACHE.try_lock().ok().filter(|c| c.valid).map(|c| HudCamera {
        pos: c.pos,
        right: c.right,
        fwd: c.fwd,
        up: c.up,
        vfov_deg: c.vfov_deg,
    });
    let now = crate::clock::now();
    let players = rt
        .peers
        .iter()
        .map(|p| {
            let at = p.effective_visual_pos(now_ms);
            // Just over the head, or over the roof of the vehicle.
            let lift = if p.in_vehicle { 1.25 } else { 0.92 };
            HudPlayer {
                id: p.peer_id,
                name: p.name.clone(),
                head: (p.has_valid_pose && at.iter().all(|v| v.is_finite()))
                    .then_some([at[0], at[1], at[2] + lift]),
                health_pct: p.health_pct.min(100),
                dead: p.has_valid_pose && ((p.action_flags & ACT_DEAD) != 0 || p.health_pct == 0),
                silent_ms: now.saturating_duration_since(p.last_rx).as_millis().min(60_000) as u32,
                rtt_ms: ping_of(p),
            }
        })
        .collect();
    let chat = rt
        .chat_history
        .iter()
        .map(|c| HudChat { number: c.number, sender: c.sender.clone(), text: c.text.clone() })
        .collect();
    HudView {
        at: Instant::now(),
        host: rt.mode == COOP_MODE_HOST,
        own_name: rt.player_name.clone(),
        rtt_ms: ping_shown(rt),
        camera,
        players,
        chat,
        shoot: effective_friendly_fire(),
        race: hud_race_of(rt, now_ms),
    }
}

fn hud_race_of(rt: &CoopRuntime, now_ms: u64) -> Option<HudRace> {
    let ms = |from: u64, to: u64| to.saturating_sub(from).min(u64::from(u32::MAX)) as u32;
    let race = &rt.race;
    let phase = match race.phase {
        RACE_PHASE_COUNTDOWN => {
            HudRacePhase::Countdown { left_ms: ms(now_ms, race.countdown_end_ms) }
        }
        RACE_PHASE_LIVE => HudRacePhase::Live { ms: ms(race.race_start_ms, now_ms) },
        RACE_PHASE_FINISHED => HudRacePhase::Over,
        _ => return None,
    };
    let mut finish = race.finish_pos;
    if finish[2].abs() < 0.01 {
        // A place on the map has no height: shown at the camera's.
        finish[2] = COOP_CAM_CACHE.try_lock().map_or(0.0, |c| c.pos[2]);
    }
    let rows = race.standings.iter().map(|r| HudRacer {
        name: r.name.clone(),
        own: r.peer_id == rt.local_peer_id,
        done_ms: r.finished.then_some(r.elapsed_ms),
        metres: r.dist_to_finish_m,
    });
    Some(HudRace { phase, finish, rows: rows.collect() })
}

/// The number of the last chat line of the run (0: none yet).
pub fn hud_last_chat() -> u64 {
    CHAT_NUMBER.load(Ordering::Relaxed)
}

#[cfg(test)]
mod leonida_hud_tests {
    use super::*;

    /// A host with one guest over this PC's own loopback: the player, the camera and the chat are
    /// there after an update, and nothing is once the session is left.
    #[test]
    fn a_session_shows_its_players_as_the_last_update_left_them() {
        let _guard = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = leave_lobby();
        assert!(hud_view().is_none());
        let bound = host_lobby(0, "HudHost").expect("host lobby");
        let port: u16 = bound.rsplit(':').next().unwrap().parse().unwrap();
        let guest = UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).expect("a socket");
        let state = CoopPacket {
            kind: PKT_STATE,
            peer_id: 0x4855_4401,
            name: "HudGuest".into(),
            platform: PlatformTag::PcWindows,
            pos: [100.0, 215.0, 10.0],
            health_pct: 60,
            seq: 1,
            ..CoopPacket::default()
        };
        let _ = guest.send_to(&state.encode(), (Ipv6Addr::LOCALHOST, port));
        update_camera_cache(
            [100.0, 200.0, 11.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            60.0,
        );
        let local = LocalCoopFrame { pos: [100.0, 200.0, 10.0], ..LocalCoopFrame::default() };
        for _ in 0..200 {
            let _ = tick_network_and_peers(&local);
            if hud_view().is_some_and(|v| !v.players.is_empty()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let before = hud_last_chat();
        assert!(send_chat("hello"));
        let _ = tick_network_and_peers(&local);
        let view = hud_view().expect("a session");
        assert!(view.host && view.own_name == "HudHost");
        let [player] = &view.players[..] else { panic!("one player: {:?}", view.players) };
        assert_eq!((player.name.as_str(), player.health_pct, player.dead), ("HudGuest", 60, false));
        let head = player.head.expect("where they are");
        assert!((head[0] - 100.0).abs() < 0.5 && (head[1] - 215.0).abs() < 0.5, "{head:?}");
        assert!((head[2] - 11.15).abs() < 0.5, "over the body: {head:?}");
        let camera = view.camera.expect("the camera");
        assert_eq!((camera.pos, camera.vfov_deg), ([100.0, 200.0, 11.0], 60.0));
        let line = view.chat.last().expect("the line");
        assert!(line.number > before && line.text == "hello" && line.sender.ends_with("HudHost"));
        let _ = leave_lobby();
        assert!(hud_view().is_none());
    }
}
