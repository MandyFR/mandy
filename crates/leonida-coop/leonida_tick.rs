// Leonida's part of the co-op engine's game-thread side: included into `hook.rs` so it can reach
// that module's private queues. Written for Leonida; it does what Menyoo DX12's
// `menyoo_main_tick_trampoline` does for co-op and nothing else (no trainer loops), and Leonida
// calls it from its own script-thread tick instead of patching the title's main-tick call.

/// Hands the co-op engine the title's image base and address table, once. Afterwards the engine
/// treats the main thread as attached: its commands queue and [`leonida_tick`] runs them.
pub fn leonida_attach(base: u64, rvas: RvaTable) {
    let mut guard = HOOK_STATE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_some() {
        return;
    }
    *guard = Some(ActiveHook {
        callsite: 0,
        orig_rel32: 0,
        stub_mem: std::ptr::null_mut(),
        base,
        rvas: Arc::new(rvas),
    });
    crate::guard::set(true);
    HOOK_INSTALLED.store(true, Ordering::Release);
}

/// Whether [`leonida_tick`] has something to do: a session, one just left whose characters are
/// still to go, a character still to be made or taken away, or a queued command.
pub fn leonida_needs_tick() -> bool {
    HAS_QUEUED_CMDS.load(Ordering::Acquire)
        || crate::coop::is_active()
        || crate::coop::has_pending_despawns()
        || crate::creation::busy()
}

/// The next character the session's queue has the title make, for the application's drain (one per
/// update, the players' before the passers-by: `crate::creation`). The application makes it with the
/// title's own asynchronous creation and tells the queue how it went (`crate::creation::asked`,
/// `made`, `ended`, `requeue`, `refuse`). While it does not look, the engine makes them itself at the
/// end of its step.
pub fn leonida_creation_next() -> Option<crate::creation::Order> {
    let (base, rvas) = leonida_attached()?;
    crate::creation::next_async(|order| coop_order_model_ready(base, &rvas, order))
}

/// The engine's own creation of the next character, where the application does not drain the queue.
fn step_direct_creation(base: u64, rvas: &RvaTable) {
    let Some(order) = crate::creation::next_direct(|order| coop_order_model_ready(base, rvas, order)) else {
        return;
    };
    match create_coop_ped_direct(base, rvas, &order) {
        0 => crate::creation::refuse(order.key),
        ped => crate::creation::made_direct(order.key, ped),
    }
}

/// The base and table [`leonida_attach`] was given.
pub fn leonida_attached() -> Option<(u64, Arc<RvaTable>)> {
    HOOK_STATE
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|h| (h.base, Arc::clone(&h.rvas))))
}

/// One game-thread step of the co-op engine: runs the queued co-op commands, then the session's
/// per-frame work (other players' characters and vehicles, the world, missions). Cheap when no
/// session is on and nothing is queued.
pub fn leonida_tick() {
    IN_MAIN_TICK.with(|c| c.set(true));
    let _reentrancy_guard = MainTickReentrancyGuard;
    let tick = MAIN_TICKS_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    crate::creation::begin_update();
    trainer::note_safe_mem_tick(tick);
    if tick % 1800 == 0 {
        trainer::bump_safe_mem_epoch();
    }
    let has_coop = crate::coop::is_active()
        || crate::coop::has_pending_despawns()
        || crate::coop::has_pending_auto_join()
        || crate::creation::busy();

    let mut batch: Vec<MainThreadCmd> = Vec::new();
    if HAS_QUEUED_CMDS.load(Ordering::Acquire)
        && let Ok(mut q) = CMD_QUEUE.try_lock()
    {
        while let Some(c) = q.pop_front() {
            if crate::guard::refuses(&c) {
                tracing::warn!("online: a command from outside refused");
                continue;
            }
            batch.retain(|prev| !cmd_is_same_coalesce_slot(prev, &c));
            batch.push(c);
        }
        HAS_QUEUED_CMDS.store(!q.is_empty(), Ordering::Release);
    }
    if batch.is_empty() && !has_coop {
        MAIN_TICKS.store(tick, Ordering::Release);
        return;
    }
    let Some((base, rvas)) = HOOK_STATE
        .try_lock()
        .ok()
        .and_then(|g| g.as_ref().map(|h| (h.base, Arc::clone(&h.rvas))))
    else {
        MAIN_TICKS.store(tick, Ordering::Release);
        return;
    };
    for cmd in batch {
        run_cmd_on_main_thread(base, &rvas, cmd);
        CMDS_EXECUTED.fetch_add(1, Ordering::Relaxed);
    }
    if has_coop {
        ensure_update_entity_now_hook(base, &rvas);
        step_updates_left_out(tick);
        step_coop_main_tick(base, &rvas, tick);
        step_direct_creation(base, &rvas);
    }
    MAIN_TICKS.store(tick, Ordering::Release);
}
