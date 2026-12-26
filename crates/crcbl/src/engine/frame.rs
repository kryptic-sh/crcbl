//! The hosted loop's frame: pacing, input routing, ticking, drawing and presenting.

use super::*;

/// The loop's own panels as they stood **before** this frame's pump.
///
/// Read before the pump on purpose: a key a player presses is aimed at the
/// panel that was on screen when they pressed it. The console's and the focus
/// steps read the live state instead where a panel the pump opens has to be
/// built and drawn on this frame.
#[derive(Clone, Copy, Debug)]
struct FrameSnapshot {
    /// Whether the confirm prompt was showing.
    prompting: bool,
    /// Whether the game was capturing input, the console closed.
    capturing: bool,
    /// Whether a panel was showing and taking input.
    menu_input: bool,
    /// Whether the debug console was open.
    console_showing: bool,
}

/// What the pump's batch hands the steps after it.
#[derive(Clone, Copy, Debug)]
struct FramePump {
    /// The widget id the keyboard committed, for the menu routing.
    from_keyboard: Option<crcbl_ui::WidgetId>,
    /// Whether the Steam overlay opened — a focus loss.
    overlay_opened: bool,
}

/// What the tick step hands the draw.
#[derive(Clone, Copy, Debug)]
struct TickOutcome {
    /// How many ticks ran this frame.
    ran: u64,
    /// One tick's length in seconds, as [`FrameInfo`] reports it.
    tick_dt: f64,
}

impl<S: Shell + ?Sized, G: HostedGame> Loop<S, G> {
    /// One frame: pump, route, tick the simulation to catch up with the clock,
    /// draw, present.
    ///
    /// # The trace's frame boundary is here
    ///
    /// [`crcbl_core::trace::drain`] is called once per call to this, after the
    /// body — which owns the outermost span — has returned and its guard has
    /// dropped. A drain does not disturb a span that is open across
    /// it, it *splits* it, so a drain inside the frame span would put every
    /// frame's begin in one snapshot and its end in the next and leave
    /// [`crate::perf::frame_cpu_time`] with no whole frame to read. Here is also
    /// the one place both drivers pass through: the native [`drive`] and the
    /// browser's `crcbl::web::App` both step this method and neither has to know
    /// the trace exists.
    ///
    /// # Errors
    ///
    /// [`LoopError`] if the shell or the GPU failed.
    pub fn frame(&mut self) -> Result<Flow, LoopError<G::Error>> {
        if self.budget.is_spent() {
            return Ok(Flow::Stop(ExitReason::FrameBudget));
        }

        // **Deliberately outside the frame span.** This is the loop idling with
        // nothing to do, and a CPU frame time that counted the compositor's idle
        // timeout would be the timeout on every still frame — larger than any
        // GPU total, and "CPU-bound" as the answer to a question it never looked
        // at. `crate::perf` says which spans are work and which are waiting.
        //
        // **Only up to the limiter's next deadline, and not at all without
        // one.** A fixed idle here was paid in full on every frame of a
        // rendering game — nothing but input wakes a Win32 or X11 wait — which
        // put a 180 Hz panel's frames past every other vblank. The limiter owns
        // pacing; this only lets input arrive during time it would have slept.
        //
        // **While the frame is held, until the next tick instead.** No frame
        // will render at the limiter's deadline, so the only things worth
        // waking for are the answer — an event, which ends the wait — and the
        // simulation, which keeps its schedule whether or not anyone is
        // looking. See `Loop::held_idle`.
        if self.windowed {
            let idle = if self.frame_held() {
                self.held_idle()
            } else {
                self.clock_source.idle()
            };
            if let Some(idle) = idle {
                self.shell.wait_events(Some(idle));
            }
        }

        let flow = self.frame_body();
        self.record_frame_cost();
        flow
    }

    /// Whether the bundle's context is waiting for the window system to ask
    /// for a frame — see [`GameGpu::presenting_context`]. Never, for a bundle
    /// with no context.
    pub(super) fn frame_held(&mut self) -> bool {
        self.gpu
            .presenting_context()
            .is_some_and(|context| !context.frame_due())
    }

    /// How long a held frame may sleep in [`Shell::wait_events`]: until the
    /// next tick comes due, read off the frame clock on the timeline the
    /// clock source feeds it.
    ///
    /// **Always bounded.** The limiter may have no deadline at all — no limit,
    /// or one already passed — but a held frame always has a tick ahead of it
    /// once a frame has been presented, which is the only way a frame comes
    /// to be held. A wait with no bound would be the simulation stopping with
    /// the display, which is the one thing holding frames must not do; one
    /// bounded by nothing but the limiter would spin on a run with no limit.
    ///
    /// `None` on a manual clock, which [`Clock::idle`] says never waits: its
    /// time moves only when the loop steps it, so no wait brings a tick
    /// nearer.
    pub(super) fn held_idle(&self) -> Option<Duration> {
        if !matches!(self.clock_source, Clock::Real(_)) {
            return None;
        }
        self.frame_clock
            .next_tick_due()?
            .checked_sub(self.clock_source.elapsed())
            .filter(|idle| !idle.is_zero())
    }

    /// The frame proper, with the outermost span open across all of it.
    pub(super) fn frame_body(&mut self) -> Result<Flow, LoopError<G::Error>> {
        let _frame = crcbl_core::trace::span(crate::perf::FRAME_SPAN);
        let input = crcbl_core::trace::span(crate::perf::INPUT_SPAN);

        let (snapshot, mut pending) = self.frame_snapshot();
        let pumped = self.pump_frame(snapshot, &mut pending);
        let mut ui_pointer = crcbl_ui::PointerInput::default();
        if let Some(exit) = self.route_input(
            snapshot,
            &mut pending,
            pumped.from_keyboard,
            &mut ui_pointer,
        )? {
            return Ok(Flow::Stop(exit));
        }
        if let Some(exit) = self.console_frame(&mut pending, ui_pointer)? {
            return Ok(Flow::Stop(exit));
        }
        self.focus_and_pause(&pending, pumped.overlay_opened);
        if let Some(exit) = self.window_lifecycle(&pending)? {
            return Ok(Flow::Stop(exit));
        }
        drop(input);

        // The one call in the frame that sleeps, and the reason it has a span of
        // its own: the limiter holds the loop back, and time spent held back is
        // not time the CPU spent on the frame.
        let pace = crcbl_core::trace::span(crate::perf::PACE_SPAN);
        let now = self.clock_source.advance();
        drop(pace);
        self.frame_timing(now);

        // A paused frame keeps the clock and throws the ticks away, which is
        // `run_ticks`'s whole job; its docs carry the argument for why.
        let tick = crcbl_core::trace::span(crate::perf::TICK_SPAN);
        let ticked = self.tick_frame();
        drop(tick);
        self.ticks += ticked.ran;

        let draw = crcbl_core::trace::span(crate::perf::DRAW_SPAN);
        self.draw_frame(ticked);
        drop(draw);

        // After `draw_menu`, which is where the game was told whether a panel is
        // up, so a frame that opened one frees the pointer on that frame rather
        // than one later. Outside the draw span, because a shell round trip is
        // not time the frame spent drawing.
        self.reconcile_pointer_mode();
        self.reconcile_cursor();

        if let Some(exit) = self.present_frame()? {
            return Ok(Flow::Stop(exit));
        }
        Ok(Flow::Continue)
    }

    /// Takes the loop's own panel state before this frame's pump, and starts the
    /// batch from where the pointer was left.
    ///
    /// The four panel flags are read **before** the pump on purpose: a key the
    /// player presses is aimed at the panel that was on screen when they pressed
    /// it, and a toggle the batch carries is applied after the pump rather than
    /// mid-pump.
    fn frame_snapshot(&mut self) -> (FrameSnapshot, Pending) {
        // **One scale for the loop's own UI across the whole frame**, so the
        // hit tests below and the drawing after the overlay cut agree about
        // where every rectangle is. A console write to `ui_scale` in this
        // frame is the next frame's.
        self.ui_scale = self.window_ui_scale();

        // **Carrying the pointer, not defaulting it.** A batch with no pointer
        // event in it has not moved the cursor, and a menu whose hover state
        // reset every still frame would flicker.
        let mut pending = self.pointer.pending();
        // The game's map keeps its resolution trace while the debug panel
        // shows, for the input section to read (`crate::input_inspector`), and
        // pays nothing for it otherwise. Before the pump, so this frame's
        // presses are in it.
        if let Some(actions) = self.game.actions() {
            actions.set_tracing(self.debug.is_visible());
        }
        // **Last frame's menu, deliberately.** The pump runs before this
        // frame's state is known, and the menu the player is pressing keys at
        // is the one that was on screen when they pressed them. The confirm
        // prompt is a panel too, drawn over the game's, and while it is up it
        // is the panel the input goes to.
        let prompting = self.confirm.is_showing();
        let showing = self.menus.current().is_some() || prompting;
        // Last frame's answer, for `showing`'s reason. While the game captures,
        // a panel can be on screen and still take no input — see
        // `HostedGame::captures_input` — so the input half of every check
        // below reads `menu_input` rather than `showing`.
        let capturing = game_captures(&self.game, self.console.is_open());
        let menu_input = showing && !capturing;
        pending.pause_key_is_games = capturing;
        // **Last frame's console, for `showing`'s reason.** The panel the player
        // is typing at is the one that was on screen when they typed, and the
        // toggle this batch carries is applied below rather than mid-pump.
        let console_showing = self.console.is_open();
        (
            FrameSnapshot {
                prompting,
                capturing,
                menu_input,
                console_showing,
            },
            pending,
        )
    }

    /// Pumps the shell, Steam and the pads, and records the batch on the loop.
    ///
    /// Returns the keyboard's committed widget for the menu routing and whether
    /// the Steam overlay opened.
    fn pump_frame(&mut self, snapshot: FrameSnapshot, pending: &mut Pending) -> FramePump {
        let FrameSnapshot {
            prompting,
            capturing,
            menu_input,
            console_showing,
        } = snapshot;
        let game = &mut self.game;
        // Last frame's answer, for `showing`'s reason once more: the pump reads
        // the edits a key makes, and whether the field was taking them is a
        // fact about the tree that was on screen when the key was pressed.
        let console_editing = self.console.is_editing();
        let console = &mut self.console;
        let text_pump = &mut self.text_pump;
        // Last frame's duration, which is the time since the last pump: this
        // frame's clock is not advanced until after the input is read.
        let since_last_pump = self.frame_clock.render_dt_secs();
        // The pad's half of what the menu claims, read before the pump
        // borrows the map.
        let panel_has_input = menu_input || console_showing;
        let menu_pad_buttons = menu::menu_pad_buttons(&self.menu_actions);
        let pad_claims = &mut self.pad_claims;
        let mut menu = MenuPump::over_prompt(
            &mut self.menus,
            prompting.then(|| self.confirm.menus_mut()),
            &mut self.held_keys,
            &mut self.menu_actions,
            menu_input && !console_showing,
            console_showing,
            since_last_pump,
        );
        // The character the toggling key produced, which must not be typed into
        // the field it just opened — debug-console decision 5
        // (`docs/tooling.md`). Set from the key event itself rather than from
        // `Pending::toggle_console`, because a *repeat* of the key commits text
        // too and does not toggle anything.
        let mut swallow_text = false;
        let gpu = &mut self.gpu;
        self.shell.pump(&mut |event| {
            // **Every event, before anything can return early**: a frame
            // request's answer, or the window's destruction after which none
            // will come, is what lets a held frame present.
            if let Some(context) = gpu.presenting_context() {
                context.observe(&event);
            }
            if toggles_console(&event) {
                swallow_text = true;
            }
            // The window's business, the pointer, focus loss and the loop's
            // four reserved keys are all folded by `Pending::observe`; the
            // console takes the keys it acts on itself and the text pump the
            // ones that edit its field; the menu's three, the console's blanket
            // claim and the held-key list are `MenuPump`'s. What comes back
            // from that is the key the *game* should see.
            if pending.observe(&event) == Handled::Loop {
                if let Some(code) = fresh_press(&event)
                    && let Some(by) = reserved_key_use(code)
                    && let Some(actions) = game.actions()
                {
                    actions.trace_claimed(crate::input::TracedInput::Key(code), by);
                }
                return;
            }
            if swallow_text && matches!(event, ShellEvent::TextCommit { .. }) {
                swallow_text = false;
                return;
            }
            if console_showing {
                console.observe(&event);
            }
            // **Whatever the console is doing**, because the clipboard answer
            // this matches by request id may arrive frames after the panel that
            // asked for it was shut.
            text_pump.observe(&event, console_editing);
            if !console_showing && let ShellEvent::TextCommit { text, .. } = &event {
                game.text_event(text);
            }
            // **Every key, open console or not**, so the map hears the release
            // of a key held into the panel — which is what lets the console
            // open without the loop letting go of the menu's keys by hand.
            if let Some((code, pressed)) = menu.observe(&event) {
                game.key_event(code, pressed);
            } else if let Some(code) = fresh_press(&event)
                && let Some(actions) = game.actions()
            {
                // A fresh press the pump kept from the game: the open console
                // claims every key, a panel with input the keys it binds.
                let by = if console_showing {
                    "the console"
                } else {
                    "the loop's menu"
                };
                actions.trace_claimed(crate::input::TracedInput::Key(code), by);
            }
        });
        // Steam, between the two: after the shell, as its overlay is a focus
        // loss like the window's, and before the pads, whose Steam Input
        // devices arrive in this pump.
        #[cfg(all(
            feature = "steam",
            target_pointer_width = "64",
            any(target_os = "linux", target_os = "windows", target_os = "macos")
        ))]
        let overlay_opened = steam::pump(&mut *game);
        #[cfg(not(all(
            feature = "steam",
            target_pointer_width = "64",
            any(target_os = "linux", target_os = "windows", target_os = "macos")
        )))]
        let overlay_opened = false;
        // **The pads, after the shell's events and in the same pump**, so the
        // menu hears them on last frame's panel exactly as it heard the keys.
        // Each event goes to the menu's map and to the game once each, the
        // game's with the buttons the menu claimed cleared, and never to the
        // game's own map: see `HostedGame::gamepad_event`.
        //
        // **Not while the window is unfocused.** A pad reports whatever has
        // focus, and a player who alt-tabbed away is not playing: the events
        // are still polled, so none are left to arrive stale on refocus, and
        // handed to nobody.
        self.focused = pending.focus.unwrap_or(self.focused);
        let focused = self.focused;
        if let Some(pads) = &mut self.pads {
            pads.poll(&mut |event| {
                if !focused {
                    return;
                }
                menu.observe_pad(&event);
                game.gamepad_event(&pad_claims.for_game(&event, panel_has_input, menu_pad_buttons));
            });
        }
        // The pad's pause is the key's, so it closes an open console first
        // below; and East on a paused panel resumes, which is what Escape does
        // there.
        pending.toggle_pause |= !capturing && (menu.pause || (menu.back && self.paused));
        let from_keyboard = menu.activated;
        self.events += pending.count;
        FramePump {
            from_keyboard,
            overlay_opened,
        }
    }

    /// Routes this frame's pointer, contacts, buttons, wheel and drops, and hands
    /// the game's pending frame limit and setting change on.
    ///
    /// Also fills `resolved_pointer` with the pointer in the logical pixels the
    /// loop's own UI is laid out in, which the console's frame is drawn against.
    ///
    /// # Errors
    ///
    /// [`LoopError`] if applying a menu action failed.
    fn route_input(
        &mut self,
        snapshot: FrameSnapshot,
        pending: &mut Pending,
        from_keyboard: Option<crcbl_ui::WidgetId>,
        resolved_pointer: &mut crcbl_ui::PointerInput,
    ) -> Result<Option<ExitReason>, LoopError<G::Error>> {
        let FrameSnapshot {
            prompting,
            menu_input,
            console_showing,
            ..
        } = snapshot;
        // Hit-tested against **this** frame's layout, which is why the pointer
        // is resolved here and not inside the pump: the rectangles depend on the
        // framebuffer's size, and a click checked against last frame's would
        // miss on the frame a resize lands.
        // Before `resolve`, which is what folds this batch's position in: a
        // frame whose pump carried no pointer event has not moved the pointer,
        // and a game told it moved to where it already was would treat a resting
        // cursor as the player asking for something every frame.
        let pointer_moved = pending.pointer != self.pointer.at();
        let pointer_input = self.pointer.resolve(pending);
        // The same pointer in the logical pixels the loop's own UI is laid out
        // in, which is what every hit test against it below is made with.
        let ui_pointer = crcbl_ui::PointerInput {
            pos: pointer_input.pos / self.ui_scale,
            ..pointer_input
        };
        *resolved_pointer = ui_pointer;
        // **A press that began before the panel did is not the panel's.**
        //
        // `UiState` latches a button while the pointer is *down* over it, so a
        // pointer that was already held when a menu opened latches whatever
        // button appeared underneath and fires it on release — a click the
        // player never made on a panel that was not there when they pressed.
        // Rare with a mouse, and the ordinary case on a phone: the thumb
        // holding an on-screen stick **is** the emulated pointer, so every menu
        // opened with the other hand opens under a held press.
        //
        // The rule is the mirror of the one three lines down, where a press
        // over a panel does not reach the game: whoever the press was made on
        // keeps it until it is released.
        if pending.pointer_pressed && menu_input {
            self.menu_owns_press = true;
        }
        // **The console is over everything, so it gets the pointer first.** It
        // answers whether the cursor is on the panel; a press there is the
        // console's and must not also latch a menu button underneath it, which
        // is `menu_owns_press`' rule applied to a panel the loop draws last.
        // **Against last frame's panel, deliberately.** The console's own frame
        // runs below, after the toggle this batch may carry, so that a panel
        // opened by a key or by the on-screen button is built and drawn on the
        // frame it opened. What is wanted *here* is only whether the press
        // belongs to the console rather than to a menu under it, and the panel
        // is the top `CONSOLE_HEIGHT_FRACTION` of the frame whichever frame you
        // ask on — a resize is the one case this is a frame behind.
        let console_took_pointer = self.console.covers(ui_pointer.pos);
        let panel_pointer = crcbl_ui::PointerInput {
            down: ui_pointer.down && self.menu_owns_press && !console_took_pointer,
            released: ui_pointer.released && self.menu_owns_press && !console_took_pointer,
            ..ui_pointer
        };
        let extent = self.ui_extent();
        let from_pointer = if prompting {
            self.confirm
                .menus_mut()
                .point(extent, self.gpu.atlas(), panel_pointer)
        } else {
            self.menus.point(extent, self.gpu.atlas(), panel_pointer)
        };
        if pending.pointer_released {
            self.menu_owns_press = false;
        }
        for id in [from_keyboard, from_pointer].into_iter().flatten() {
            if prompting {
                self.answer_prompt(id);
            } else if let Some(action) = MenuAction::from_id(id, G::menu_action) {
                self.apply(action)?;
            }
        }

        // **Contacts before the pointer**, which is the order they exist in:
        // the finger is the event, and the emulated pointer is derived from it
        // by the platform. A game whose on-screen control took the contact has
        // to be able to say that the pointer press the *same* finger raised is
        // that control's and not a flap — see
        // [`PauseControl::takes_pointer`](pause::PauseControl::takes_pointer) —
        // and it can only say so once it has heard about the finger.
        //
        // One call per event and none merged, because a tap is a `Began` and an
        // `Ended` in one batch and a game that only heard the last of them
        // would never see a finger land.
        // **Where the console's own on-screen button is**, laid out from this
        // frame's extent so a contact in this batch is hit-tested against the
        // rectangle the frame is about to draw rather than the last one's. In
        // logical pixels: a contact arrives normalised, so the button maps it
        // onto the logical extent and needs no scale of its own.
        self.console_button
            .layout(self.ui_extent(), self.gpu.atlas());
        for touch in std::mem::take(&mut pending.touches) {
            let at = normalised(touch.at, self.gpu.extent());
            // Before the bookkeeping below moves it: the first contact of a
            // gesture is the one down while `live_contacts` is empty, which is
            // exactly the rule the platform used to pick the finger it emulates
            // the pointer with. See `Self::pointer_contact`.
            if matches!(touch.phase, crcbl_core::input::TouchPhase::Began)
                && self.live_contacts.is_empty()
            {
                self.pointer_contact = Some(touch.contact);
            }
            self.live_contacts.retain(|(id, _)| *id != touch.contact);
            if touch.phase.ends_contact() {
                if self.pointer_contact == Some(touch.contact) {
                    self.pointer_contact = None;
                }
            } else {
                self.live_contacts.push((touch.contact, at));
            }
            // **A finger has arrived**, which is what puts the console's own
            // on-screen keyboard and this button on screen at all — see
            // `crate::debug_console::Console::note_contact`. Every contact,
            // including the ones the button below refuses, for that method's
            // reason.
            self.console.note_contact();
            let update = TouchUpdate {
                contact: touch.contact,
                phase: touch.phase,
                at,
            };
            // **The console's button before the menu and the game**, which is
            // the order `console_took_pointer` already puts the panel in: the
            // console is drawn over everything, so a finger that landed on it
            // landed on nothing underneath.
            if self.console_button.touch(update) {
                continue;
            }
            // The menu's turn at this finger, before the game's — the same
            // order the pointer's half above takes, and for the same reason: a
            // button fires on the batch the player pressed it in.
            if let Some(id) = self.route_contact_to_menu(&touch)
                && let Some(action) = MenuAction::from_id(id, G::menu_action)
            {
                self.apply(action)?;
            }
            self.game.touch_event(update);
        }

        // **The buttons and the wheel before the pointer**, so a press and the
        // movement that follows it inside one batch arrive in the order the hand
        // made them: a pan that started this frame must see this frame's motion,
        // or the first sixteen milliseconds of every drag are dropped. Neither
        // is offered to the menu first, because a menu claims neither — see
        // [`HostedGame::button_event`].
        for (button, pressed) in std::mem::take(&mut pending.buttons) {
            if pressed {
                if !self.held_buttons.contains(&button) {
                    self.held_buttons.push(button);
                }
            } else {
                self.held_buttons.retain(|held| *held != button);
            }
            self.game.button_event(button, pressed);
        }
        for delta in std::mem::take(&mut pending.scrolls) {
            // The wheel is the console's while it is open — it is the only thing
            // on screen with a scrollback — and the game's the rest of the time.
            if console_showing {
                self.console.scroll(delta);
            } else {
                self.game.wheel_event(delta);
            }
        }
        // Beside the button and wheel dispatch because a drop is the same kind
        // of thing: an event the loop has nothing of its own to say about. One
        // call per file, in the order the shell reported them — see
        // [`HostedGame::dropped_file`].
        for path in std::mem::take(&mut pending.dropped) {
            self.game.dropped_file(&path);
        }

        // What is left of the pointer once the menu and the game's own controls
        // have had it. `showing` is
        // last frame's menu for the same reason the keyboard's claim is: the
        // panel the player tapped is the one that was on screen when they did.
        let at = pointer_moved
            .then_some(pending.pointer)
            .flatten()
            .map(|point| normalised(point, self.gpu.extent()));
        // **The finger on the console's button is also the emulated pointer**,
        // and a game bound to a pointer press would flap or serve on the way to
        // opening the console. `ConsoleButton::takes_pointer` says so, and says
        // `false` on every machine nobody has touched.
        let console_button_took = self.console_button.takes_pointer(PointerUpdate {
            at,
            pressed: pending.pointer_pressed,
            ..PointerUpdate::default()
        });
        let pressed =
            pending.pointer_pressed && !menu_input && !console_took_pointer && !console_button_took;
        // `|| pressed` because a tap faster than a frame is one batch, and its
        // release has to go out with the press it answers — which on a phone is
        // every tap. Without it the game keeps the button down, and the *next*
        // tap raises no edge: the first one works and the second does nothing,
        // which is the shape a single-tap test cannot see.
        let released = pending.pointer_released && (self.pointer_in_game || pressed);
        // Delivered whether or not a menu is on screen, exactly as `at` is: a
        // place is not a command and neither is a movement, and a camera that
        // stopped following the hand while a panel was up would be a camera the
        // user cannot line up before dismissing it. What a menu claims is the
        // *press*, three lines above.
        let motion = pending.motion;
        if pressed || released || at.is_some() || motion.is_some() {
            self.pointer_in_game = (self.pointer_in_game || pressed) && !released;
            self.game.pointer_event(PointerUpdate {
                at,
                motion,
                pressed,
                released,
            });
        }

        // A settings row fired this frame: hand the limit it asked for to the
        // clock before it is advanced, so the frame about to run is the first
        // one the new cap paces.
        if let Some(limit) = self.game.take_pending_frame_limit() {
            self.clock_source.set_limit(limit);
        }
        // A display row fired: applied live and held for the player, here
        // where the window and the swapchain are in hand.
        if let Some((key, value)) = self.game.take_pending_change() {
            self.propose(&key, &value);
        }

        Ok(None)
    }

    /// Applies the console's takeover for this batch, toggles and draws the
    /// console, and drains the asks it recorded.
    ///
    /// Answers [`ExitReason::Quit`] when the console's `quit` command asked the
    /// run to end.
    ///
    /// # Errors
    ///
    /// No fallible work in this step; the result matches the steps that can end
    /// the loop.
    fn console_frame(
        &mut self,
        pending: &mut Pending,
        ui_pointer: crcbl_ui::PointerInput,
    ) -> Result<Option<ExitReason>, LoopError<G::Error>> {
        // **The console's takeover, and the held-key repair beside it.** A game
        // told a key is down and never told it came up walks south for the rest
        // of the run — the repair `MenuPump::observe` documents for a menu
        // opening over a held key, owed here for the same reason and discharged
        // the same way. The other direction needs nothing: the console claims
        // both edges of every key it takes, so the game sees matched pairs.
        // **The on-screen button folds into the key's own request**, so the
        // held-key repair below and the swallowed character above are the same
        // code for a tap as for a press — a second toggle path would be a
        // second place for a game to be left holding a key.
        //
        // **The loop's own map is not let go of here, and used to be.** The
        // console withheld every key from the map as well as from the game, so
        // a key held into it was never heard to come up and the menu's map had
        // to be released by hand. The console is in the context stack now:
        // `MenuPump` feeds the map every key whether or not the panel is up, so
        // the map hears the release itself.
        pending.toggle_console |= self.console_button.take_fired();
        if pending.toggle_console {
            if !self.console.is_open() {
                let game = &mut self.game;
                for key in std::mem::take(&mut self.held_keys) {
                    game.key_event(key, false);
                }
            }
            self.console.toggle();
        }
        // **The console's whole frame**, not only its hit test: the panel is an
        // element tree now, and a tree is built once — building it twice would
        // latch the **Send** button's click twice and take the field's edits
        // twice. Here, after the toggle, so a panel that opened on this batch is
        // built and drawn on this frame; and still in the input phase, so a line
        // the pointer submits reaches `drain_console` below on the frame it was
        // sent.
        self.console.frame(
            self.ui_extent(),
            self.gpu.atlas(),
            ui_pointer,
            self.text_pump.frame(self.frame_clock.render_dt()),
        );
        // Here rather than inside the pump: that closure was borrowing the
        // shell, and a clipboard offer or read is something to ask the shell
        // for. This is the **one** clipboard path — `Loop::ask_for_paste` and
        // the console's own request are gone, folded into the field's own
        // `Edit::Paste`, which is what every other text input already asks
        // through.
        let requests = self.console.take_clipboard_requests();
        self.text_pump
            .serve(requests, self.shell.as_mut(), self.window);
        self.text_pump.engage(
            self.console
                .is_editing()
                .then_some(crate::shell::TextPurpose::Normal),
            self.shell.as_mut(),
            self.window,
        );
        self.text_pump.place(
            self.console.text_input_area(),
            self.ui_scale,
            self.shell.as_mut(),
            self.window,
        );
        // Where a console write reaches the frame. `Binding`s record into a
        // `settings::Deferred` because they are handed their host as
        // `&mut dyn Any` and cannot hold a borrow of the renderer; this is the
        // drain that arrangement is built around.
        self.drain_console();
        self.drain_binds();
        self.drain_sim_sets();
        self.drain_saves();
        self.drain_profile_capture();
        self.apply_debug_view();
        if self.console.host_mut().engine_mut().take_quit() {
            return Ok(Some(ExitReason::Quit));
        }

        Ok(None)
    }

    /// Toggles the debug overlay, discharges a focus loss, applies the pause, and
    /// keeps the loop's UI contexts stacked as the panels were left.
    fn focus_and_pause(&mut self, pending: &Pending, overlay_opened: bool) {
        if pending.toggle_debug_overlay {
            self.debug.toggle();
        }
        // Before the pause toggle, so a batch carrying both a focus loss and an
        // Escape resolves as "paused, then the player unpaused" rather than the
        // reverse. Taken every frame, like the pause request below, and one
        // path for both causes: the obligations are the window's either way.
        let game_focus_lost = self.game.take_pending_focus_loss();
        if pending.focus_lost || game_focus_lost || overlay_opened {
            let game = &mut self.game;
            lose_focus(&mut self.held_keys, &mut self.paused, |key| {
                game.key_event(key, false);
            });
            // The pads' half. The loop never feeds the game's map — the game
            // feeds it from `gamepad_event`, or from a backend of its own — so
            // it reaches the map the game hands over, and a pad button held
            // through the alt-tab stays released until the player lets go of
            // it. After this frame's pads, so a press in the same batch as the
            // focus loss is released too.
            if let Some(actions) = self.game.actions() {
                actions.release_gamepads();
            }
            menu::release_menu_keys(&mut self.menu_actions);
            self.menu_actions.release_gamepads();
            // The same obligation for the button: no platform sends the release
            // for a pointer that was down when focus left, and a game still
            // holding it sees no edge on the next tap.
            if self.pointer_in_game {
                self.pointer_in_game = false;
                self.game.pointer_event(PointerUpdate {
                    at: None,
                    motion: None,
                    pressed: false,
                    released: true,
                });
            }
            // And the same for every non-primary button that was down. A pan
            // drag left running across an alt-tab resumes from wherever the
            // pointer comes back, which is a model that leaps.
            for button in std::mem::take(&mut self.held_buttons) {
                self.game.button_event(button, false);
            }
            // A finger that was pressing a panel is holding a press nobody will
            // finish, and the menu's is the same obligation: dropped rather than
            // fired, because the window going away is not a tap.
            self.pointer_contact = None;
            if self.menu_contact.take().is_some() {
                self.menus.cancel_press();
            }
            // And the same for every finger that was down. **Cancelled, not
            // ended**: the player did not lift it, so a stick centres and a
            // charge-up does not fire. Each keeps its last position, which is
            // where the finger was when the window went away.
            for (contact, at) in std::mem::take(&mut self.live_contacts) {
                self.game.touch_event(TouchUpdate {
                    contact,
                    phase: crcbl_core::input::TouchPhase::Cancelled,
                    at,
                });
            }
        }
        // Taken every frame rather than only when the key did not fire, so a
        // press left pending behind an Escape is not still waiting on the next
        // frame to toggle the pause a second time. Both in one frame is one
        // toggle: the player asked once, with two fingers or with two hands.
        let pause_control = self.game.take_pending_pause();
        // **Escape closes the console before it pauses the game** —
        // debug-console decision 5. One press does one thing, and the thing on
        // top of the frame is what it does it to.
        let escape_closed_console = pending.toggle_pause && self.console.is_open();
        if escape_closed_console {
            self.console.close();
        }
        let console_pause = self.console.host_mut().engine_mut().take_pause();
        if (pending.toggle_pause && !escape_closed_console) || pause_control || console_pause {
            self.paused = !self.paused;
            log::info!("game {}", if self.paused { "paused" } else { "resumed" });
        }
        // **The two reserved contexts, in the order they stack.** Last in the
        // frame, so both read the panels as this frame left them: a console the
        // on-screen button just opened has input now, and one Escape just shut
        // has no engaged field now.
        //
        // `ui` is only ever **pushed** here and never popped, which is the whole
        // reason this is not one call. A panel that opened on this frame needs
        // `ui` underneath `text` before `text` goes on, or a typed W would be
        // `ui_move` on the map rather than a character; but popping `ui` here
        // could find `text` still above it on a frame that shut both, and the
        // stack refuses an out-of-order pop rather than hiding it. So the pop
        // stays where it was — `MenuPump::new`, at the top of the next frame,
        // by which time `text` has come off below.
        if (self.menus.current().is_some() || self.confirm.is_showing() || self.console.is_open())
            && !self
                .menu_actions
                .is_context_active(crate::input::ui::CONTEXT)
        {
            self.menu_actions
                .push_context(crate::input::ui::CONTEXT)
                .expect("the loop's map declares the ui context");
        }
        crate::input::text::sync(&mut self.menu_actions, self.console.is_editing())
            .expect("the loop's map declares the text context and nothing pushes over it");
    }

    /// Applies fullscreen and the mode check, then the window's own news:
    /// destruction, a close request, and a resize.
    ///
    /// The fullscreen toggle runs before the destroyed check, so a batch that
    /// carries both still writes the mode the key asked for.
    ///
    /// # Errors
    ///
    /// [`LoopError`] if a close reply or the resize was refused.
    fn window_lifecycle(
        &mut self,
        pending: &Pending,
    ) -> Result<Option<ExitReason>, LoopError<G::Error>> {
        if pending.toggle_fullscreen {
            self.toggle_display_mode();
        }
        // Once per transition, not once per frame: a backend that cannot do
        // fullscreen at all would otherwise print a line every frame forever.
        self.mode.check(self.shell.as_ref(), self.window);

        if pending.destroyed {
            return Ok(Some(ExitReason::WindowDestroyed));
        }
        if pending.close_requested {
            accept_close(self.shell.as_mut(), self.window)?;
            return Ok(Some(ExitReason::CloseRequested));
        }
        if let Some(size) = pending.resized {
            self.gpu.resize((size.width, size.height))?;
        }

        Ok(None)
    }

    /// Records the frame time just measured: feeds `now` to the frame clock,
    /// ticks the confirm countdown, records the debug frame, and tells the
    /// console how fast the run is going.
    fn frame_timing(&mut self, now: Duration) {
        self.frame_clock.update(now);
        // On the frame time just measured, which is what makes a countdown a
        // test can step and a held-back loop holds.
        self.tick_confirm();
        // Recorded whether or not the panel is visible — a window that only
        // fills while you are looking at it shows two seconds of nothing every
        // time you press F3.
        self.debug.record(self.frame_clock.render_dt());
        // What the console's `fps` command reads. Overwritten rather than
        // queued: the answer to "how fast is this running" is about the frame
        // that just happened, not about a backlog of old ones.
        let render_secs = self.frame_clock.render_dt_secs();
        self.console.host_mut().engine_mut().set_frame_timing(
            if render_secs > 0.0 {
                1.0 / render_secs
            } else {
                0.0
            },
            render_secs * 1000.0,
        );
    }

    /// Runs the ticks this frame owes and reports what ran and one tick's
    /// duration for the draw.
    fn tick_frame(&mut self) -> TickOutcome {
        let tick_dt = self.frame_clock.tick_dt_secs();
        let game = &mut self.game;
        let gpu = &mut self.gpu;
        let ran = run_ticks(&mut self.frame_clock, self.paused, || {
            game.tick(gpu, tick_dt)
        });
        TickOutcome { ran, tick_dt }
    }

    /// Draws this frame: the game's list, then the menu, the debug overlay and the
    /// console over it.
    fn draw_frame(&mut self, tick: TickOutcome) {
        let TickOutcome { ran, tick_dt } = tick;
        // `alpha` is read after the tick loop, never before: before, the
        // accumulator may still hold whole ticks.
        let info = FrameInfo {
            paused: self.paused,
            ticks: ran,
            alpha: self.frame_clock.alpha(),
            tick_dt,
            // The clock was updated above the pause check, which is what makes
            // this the one field here that a paused frame still moves.
            render_dt: self.frame_clock.render_dt(),
        };
        self.draw_list.clear();
        // **Every game's draw starts at one**, whichever list the bundle
        // handed back: the loop's own UI leaves its scale behind, and a game
        // that sets none draws in window pixels as it always has.
        self.draw_list.set_scale(1.0);
        self.game.draw(&mut self.gpu, &mut self.draw_list, info);
        // **Everything after this line draws over the game.** The menu goes in
        // first — its scrim, its frame, its buttons, then its labels — so the
        // game's HUD is under the scrim while the panel's own labels, the debug
        // overlay and the console stay legible on top of it. See
        // `crcbl_ui::draw_list::DrawList::begin_overlay`.
        self.draw_list.begin_overlay();
        // The engine's own UI at its own scale — the window's scale factor
        // times `ui_scale` — and not at whatever the game set for its UI.
        self.draw_list.set_scale(self.ui_scale);
        self.draw_menu();
        self.draw_debug_overlay();
        // **Last, so nothing covers it** — debug-console decision 6. The
        // overlay is a developer tool that stays legible over the game; the
        // console is the one thing that stays legible over the overlay.
        self.console.draw(&mut self.draw_list, self.gpu.atlas());
        // **Over the panel**, because it is the way out as much as the way in:
        // a finger that opened the console has no key to close it with.
        self.console_button
            .render(&mut self.draw_list, self.gpu.atlas());
        self.gpu.take_draw_list(&mut self.draw_list);
    }

    /// Presents the frame unless it is held, samples the GPU counters, and
    /// records the outcome in the frame budget.
    ///
    /// # Errors
    ///
    /// [`LoopError`] if the frame request, the present or the budget check
    /// failed.
    fn present_frame(&mut self) -> Result<Option<ExitReason>, LoopError<G::Error>> {
        // **Only the present waits for the window system.** Everything above
        // — the input, the ticks, the draw lists — ran as it does on any
        // frame; a held frame hands the bundle nothing to present and the
        // device nothing to block on.
        let outcome = if self.frame_held() {
            FrameOutcome::Held
        } else {
            let present = crcbl_core::trace::span(crate::perf::PRESENT_SPAN);
            // **Before the bundle's frame, not between its acquire and its
            // present** as `Presenter::request_frame` puts it: the loop cannot
            // reach in there. What that order is for holds here too — the
            // request is pending surface state when the present commits, as
            // long as the acquire commits nothing, which is read from Mesa's
            // WSI rather than observed. Only where the compositor answers: elsewhere
            // the answer comes at the next pump whatever happens, and a pending
            // one ends every `wait_events` at once, which would cost the
            // limiter's idle above on every frame.
            if self
                .shell
                .caps()
                .contains(crcbl_shell::ShellCaps::FRAME_CALLBACK)
                && let Some(context) = self.gpu.presenting_context()
            {
                context.request_frame(self.shell.as_mut())?;
            }
            let outcome = self.gpu.frame()?;
            drop(present);

            // After the frame, because that is when the renderers have recorded
            // anything to count — and still inside the frame span, so the drain
            // that closes the frame carries its counters and its spans in one
            // snapshot.
            crate::perf::sample_counters(self.gpu.counters());
            outcome
        };

        self.budget.record(outcome)?;
        Ok(None)
    }

    /// Polls [`HostedGame::pointer_mode`] and tells the shell when the answer
    /// changed.
    ///
    /// The whole of the loop's half of that hook: the game states where the
    /// pointer should be allowed to go and this reconciles it, so a game that
    /// answers the same thing every frame reaches the shell exactly never.
    ///
    /// # Not an error path
    ///
    /// Neither a capability the backend lacks nor a refusal at the call stops
    /// the run, which is why this returns nothing. A camera grab is not
    /// something a player asked for by pressing a key — unlike
    /// [`ModeRequest::toggle`], whose `?` ends a frame — and a shell that
    /// declines one leaves a game with a visible cursor rather than a game that
    /// cannot run. Both outcomes are logged once per change of mind rather than
    /// once a frame, for the reason [`ModeRequest::check`] is.
    pub(super) fn reconcile_pointer_mode(&mut self) {
        let asked = self.game.pointer_mode();
        if asked == self.pointer_asked {
            return;
        }
        self.pointer_asked = asked;
        let want = if can_honour(self.shell.caps(), asked) {
            asked
        } else {
            log::warn!(
                "shell: {} asked for {} and this backend has none, so the pointer stays free",
                G::NAME,
                asked.as_str(),
            );
            PointerMode::Free
        };
        if want == self.pointer_mode {
            return;
        }
        if let Err(error) = self.shell.set_pointer_mode(self.window, want) {
            // Left as it was, deliberately: the shell did not move, so neither
            // does the loop's record of where it is. The game changing its mind
            // again is what asks a second time.
            log::warn!("shell: {} was refused: {error}", want.as_str());
            return;
        }
        self.pointer_mode = want;
        log::info!("shell: switched to {}", want.as_str());
    }

    /// Brings the cursor in line with what the game answers this frame.
    ///
    /// The other half of [`Self::reconcile_pointer_mode`], and simpler for one
    /// reason: there is no capability gating a cursor, so there is nothing to
    /// clamp the request to and no declined-versus-asked pair to keep apart.
    /// A backend that cannot draw a named shape still accepts the request and
    /// falls back on its own — see [`HostedGame::cursor`] — so the only failure
    /// left here is a window that has gone away.
    ///
    /// Returns nothing for the reason the pointer's reconcile does: a cursor
    /// the shell would not take is a cosmetic loss, not a run the loop should
    /// end.
    pub(super) fn reconcile_cursor(&mut self) {
        let asked = self.game.cursor();
        if asked == self.cursor {
            return;
        }
        if let Err(error) = self.shell.set_cursor(self.window, asked) {
            // Left as it was, exactly as the pointer's reconcile leaves its
            // record: the shell did not move, so a game changing its mind again
            // is what asks a second time.
            log::warn!("shell: the cursor was refused: {error}");
            return;
        }
        self.cursor = asked;
    }

    /// Closes the trace's frame and feeds the debug panel's budget row.
    ///
    /// Both halves are recorded whether or not the panel is visible, for the
    /// reason [`DebugOverlay::record`](crcbl_ui::DebugOverlay::record) is: a
    /// window that only starts filling when you look at it shows nothing for the
    /// first two seconds every time.
    ///
    /// The GPU half is *not* this frame's — the timers are frames latent by
    /// design and the profiling plan (`docs/tooling.md`) refuses to stall them
    /// — which is why it goes in by frame number and why the row shows two
    /// distributions rather than a pair. See [`crcbl_ui::budget`].
    pub(super) fn record_frame_cost(&mut self) {
        // The whole cost of a run that never turned the trace on: one relaxed
        // atomic load. `drain` takes locks, so it is not on the other side of
        // this branch by accident.
        if crcbl_core::trace::is_enabled() {
            let snapshot = crcbl_core::trace::drain();
            if let Some(cpu) = crate::perf::frame_cpu_time(&snapshot) {
                self.debug.budget.record_cpu(cpu);
            }
            if let Some(profile) = self.profile.as_mut() {
                profile.record_cpu(&snapshot);
            }
        }
        if let Some(profile) = self.profile.take_if(|profile| profile.is_complete()) {
            self.write_profile(profile);
        }
        if let Some(timings) = self.gpu.timings()
            && !timings.is_empty()
        {
            if let Some(elapsed) = timings.elapsed_nanos {
                self.debug
                    .budget
                    .record_gpu(timings.frame, Duration::from_nanos(elapsed));
            }
            self.passes.record(timings);
            if let Some(profile) = self.profile.as_mut() {
                profile.record_gpu(timings);
            }
        }
    }

    /// Gathers this frame's debug sections and draws the panel.
    ///
    /// The GPU timings are a `Some` check because a device without timestamp
    /// queries has no timers at all.
    ///
    /// The counters section has no such condition — every bundle answers
    /// [`GameGpu::counters`] — but it is the **previous** frame's, because this
    /// runs before [`GameGpu::frame`] has recorded anything. Uniformly so: the
    /// whole section lags by one frame rather than one row of it lagging beside
    /// a live neighbour. See [`crcbl_render::counters`].
    pub(super) fn draw_debug_overlay(&mut self) {
        self.debug.begin_frame();
        if let Some(timings) = self.gpu.timings() {
            self.debug.panel.add(timings);
        }
        let counters = self.gpu.counters();
        self.debug.panel.add(&counters);
        self.game.debug_sections(&mut self.debug.panel);
        let (width, height) = self.gpu.extent();
        self.debug.render(
            &mut self.draw_list,
            glam::Vec2::new(width as f32, height as f32) / self.ui_scale,
            self.gpu.atlas(),
        );
    }
}
