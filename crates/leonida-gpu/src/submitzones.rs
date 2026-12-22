//! The submit path's zones in the profiler (builds that are its client,
//! `leonida_tracy::ON`), and the time and number of each in every build with
//! `LEONIDA_SUBMIT_STATS=1` ([`stats`]): the title's queue calls and
//! present, the frame event wait, the layer's places around a submission
//! ([`enter`]), the stages of a submission one after another inside it
//! ([`submission`], [`to`]), and the waits and host calls inside those
//! ([`within`], [`host`]).
//!
//! A place entered is a zone until its guard goes; a stage is a zone from
//! its [`to`] until the next one or the end of the place it is in. A place
//! entered inside a stage is a zone inside the stage's, its own stages end
//! with it, and the stage goes on after it: zones end in the order they
//! began.
//! A reader of the trace finds the frames by "the title's present".

use std::cell::RefCell;
use leonida_tracy::Zone;

pub(crate) mod stats;

/// A place or stage that has a zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    // `Host::submit`, stage by stage.
    /// Waiting for the submission lock.
    Lock,
    /// `plan_card_order`.
    Plan,
    /// `late_blocked` and the settle or wait it asks for.
    Blocked,
    /// The sweep, with the settle made for it.
    Sweep,
    /// `make_waiting`, `shadow::preparing`.
    Begin,
    /// The one write-watch asking, its rechecks and the settles they ask for.
    AskOnce,
    /// `run_deferred` of each list (with its planned fills' wait).
    Steps,
    /// `prelude` of each list.
    Preludes,
    /// `Batch::flush`.
    Flush,
    /// `ask_once_end`, `take_snapshots`, the settle for card results.
    Snapshots,
    PiecesSend,
    /// `texture_send`, outside what is below; first the mip handles' sends
    /// (`mips_send`): the ops taken, the wait for the compute queue put on
    /// the graphics queue, a list opened, the ops recorded, the list closed
    /// and sent, and the slots made again.
    TextureSend,
    MipsTake,
    MipsOrder,
    MipsList,
    MipsRecord,
    MipsExecute,
    MipsSlots,
    /// Then the drain of the title's texture events (`texture_drain`): until
    /// its list is open, the list recorded, closed and sent, the slots made.
    DrainList,
    DrainRecord,
    DrainExecute,
    DrainSlots,
    /// Buffer objects used under an open write lock, up again.
    OpenObjects,
    /// The pieces', buffer objects' and fed heap's copies to the copy queue,
    /// and its fence's signal.
    SmallSend,
    CopySignal,
    /// Tile mappings (`sparse::send`, `poolheap::send`).
    Tiles,
    CardBefore,
    /// `Host::sends_signal`.
    SendsSignal,
    /// The host's `ExecuteCommandLists` of the lists, its `Signal`, the
    /// card clock's signal.
    Execute,
    /// What the lists touch, between the preparation and the send.
    Touch,
    /// After the send: the ranges the flight declares, until the return.
    After,
    /// A submission that is waited for: from its execute to the return.
    Sync,
    // Outside `Host::submit`.
    /// The title's `ExecuteCommandLists`, outside what is below.
    Queue,
    /// `execute_late` around its submission: joining the line of flights.
    Join,
    /// `execute_late` after the join: the settle or wait it asks for
    /// (fewer than 256 lists in the air; bottom-of-pipe writes).
    Most,
    /// `land`: landed flights' lists reset and kept.
    Land,
    /// `queue::release_held`, outside the submissions it makes.
    Release,
    /// The title's present, outside the above.
    Present,
    /// The title's queue `Signal`.
    Signal,
    /// The title's queue `Wait`.
    Wait,
    /// The frame event wait (`frame::wait`, sleeping to the tick).
    FrameWait,
}

/// A wait or host call inside a place ([`within`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Waiting for flights to land, or for the card.
    Landings,
    /// Waiting for the submission lock outside a submission.
    Lock,
    /// A host call of the layer's own: list resets and closes,
    /// `ExecuteCommandLists`, `UpdateTileMappings`, signals.
    Host,
}

thread_local! {
    /// The zone of the stage this thread is in.
    static STAGE: RefCell<Option<Zone>> = const { RefCell::new(None) };
}

fn of(place: Place) -> Zone {
    use leonida_tracy::location as at;
    if !leonida_tracy::connected() {
        return Zone::off();
    }
    Zone::at(match place {
        Place::Lock => at!("submit: the submission lock"),
        Place::Plan => at!("submit: plan_card_order"),
        Place::Blocked => at!("submit: late_blocked"),
        Place::Sweep => at!("submit: sweep"),
        Place::Begin => at!("submit: make_waiting"),
        Place::AskOnce => at!("submit: the write-watch asking"),
        Place::Steps => at!("submit: steps (copies, refreshes, fills)"),
        Place::Preludes => at!("submit: preludes"),
        Place::Flush => at!("submit: flushes"),
        Place::Snapshots => at!("submit: snapshots"),
        Place::PiecesSend => at!("submit: pieces_send"),
        Place::TextureSend => at!("submit: texture_send"),
        Place::MipsTake => at!("mips_send: the ops taken"),
        Place::MipsOrder => at!("mips_send: behind the compute queue"),
        Place::MipsList => at!("mips_send: a list opened"),
        Place::MipsRecord => at!("mips_send: the ops recorded"),
        Place::MipsExecute => at!("mips_send: closed and sent"),
        Place::MipsSlots => at!("mips_send: slots made again"),
        Place::DrainList => at!("texture_drain: until its list is open"),
        Place::DrainRecord => at!("texture_drain: recorded"),
        Place::DrainExecute => at!("texture_drain: closed and sent"),
        Place::DrainSlots => at!("texture_drain: slots made"),
        Place::OpenObjects => at!("submit: buffer objects under an open lock"),
        Place::SmallSend => at!("submit: small_send"),
        Place::CopySignal => at!("submit: signal_copies"),
        Place::Tiles => at!("submit: tile mappings"),
        Place::CardBefore => at!("submit: card_before"),
        Place::SendsSignal => at!("submit: sends_signal"),
        Place::Touch => at!("submit: what the lists touch"),
        Place::Execute => at!("submit: execute and signal"),
        Place::After => at!("submit: after the send"),
        Place::Sync => at!("submit: waited-for submission"),
        Place::Queue => at!("the title's ExecuteCommandLists"),
        Place::Join => at!("execute_late: join the line"),
        Place::Most => at!("execute_late: the wait under 256 lists"),
        Place::Land => at!("land: lists reset"),
        Place::Release => at!("release_held"),
        Place::Present => at!("the title's present"),
        Place::Signal => at!("the title's queue Signal"),
        Place::Wait => at!("the title's queue Wait"),
        Place::FrameWait => at!("frame event wait"),
    })
}

/// A place's zone and the stage it interrupts, until the guard goes.
#[must_use]
pub(crate) struct Opened {
    zone: Option<Zone>,
    outer: Option<Zone>,
    /// With [`stats`]: the stage it interrupts.
    clock: Option<stats::Outer>,
}

/// In `place` until the guard goes.
pub(crate) fn enter(place: Place) -> Opened {
    let clock = stats::on().then(|| stats::enter(place));
    if !leonida_tracy::ON {
        return Opened { zone: None, outer: None, clock };
    }
    let zone = of(place);
    let outer = STAGE.with(|s| s.take());
    Opened { zone: Some(zone), outer, clock }
}

/// `Host::submit` until the guard goes: its first stage is the lock.
pub(crate) fn submission() -> Opened {
    let clock = stats::on().then(|| stats::enter(Place::Lock));
    if !leonida_tracy::ON {
        return Opened { zone: None, outer: None, clock };
    }
    let zone = leonida_tracy::zone!("submission");
    let outer = STAGE.with(|s| s.replace(Some(of(Place::Lock))));
    Opened { zone: Some(zone), outer, clock }
}

impl Drop for Opened {
    fn drop(&mut self) {
        if let Some(outer) = self.clock.take() {
            stats::leave(outer);
        }
        if !leonida_tracy::ON {
            return;
        }
        // Its last stage, then itself, then the stage it interrupted
        // goes on: zones end in the order they began.
        drop(STAGE.with(|s| s.take()));
        drop(self.zone.take());
        let outer = self.outer.take();
        STAGE.with(|s| *s.borrow_mut() = outer);
    }
}

/// The next stage of a submission (or the next part of a place).
pub(crate) fn to(place: Place) {
    if stats::on() {
        stats::to(place);
    }
    if !leonida_tracy::ON {
        return;
    }
    drop(STAGE.with(|s| s.take()));
    let next = of(place);
    STAGE.with(|s| *s.borrow_mut() = Some(next));
}

/// A wait or host call, until it goes ([`within`]).
#[must_use]
pub(crate) struct Within {
    _zone: Zone,
    _clock: Option<stats::Call>,
    /// A wait for the card that Reflex's verdict goes by, since when.
    card: Option<std::time::Instant>,
}

impl Drop for Within {
    fn drop(&mut self) {
        if let Some(since) = self.card {
            crate::reflex_cpu::waited_for_card(since.elapsed().as_micros() as u64);
        }
    }
}

/// A wait or host call, a zone until it goes.
pub(crate) fn within(kind: Kind) -> Within {
    use leonida_tracy::location as at;
    let clock = stats::on().then(|| stats::Call::begin(kind));
    let zone = if leonida_tracy::connected() {
        Zone::at(match kind {
            Kind::Landings => at!("wait: landings or the card"),
            Kind::Lock => at!("wait: the submission lock"),
            Kind::Host => at!("host call"),
        })
    } else {
        Zone::off()
    };
    let card = (matches!(kind, Kind::Landings) && crate::reflex_cpu::whole()).then(std::time::Instant::now);
    Within { _zone: zone, _clock: clock, card }
}

/// `f`, a host call of the layer's own ([`Kind::Host`]).
pub(crate) fn host<R>(f: impl FnOnce() -> R) -> R {
    let _host = within(Kind::Host);
    f()
}
