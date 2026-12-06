-- leonida_benchmark: the same flight for everyone, and the frame rate it gets.
--
-- With no person at the keys: it goes through the title's menus (Enter every 10 s until the player is in the
-- world), waits for the player to stand still, then flies the player as an unseen ghost along the route in
-- route.txt (the title's own camera follows; the right stick turns it to where the route looks), measures each
-- flight, writes report.txt in this folder and ends the run.
--
-- Needs LEONIDA_GAME_ACTIONS=1 (leonida.game, leonida.natives, leonida.look, leonida.exit).
-- Natives by their hashes: modpapi/scripthook-vi NativeDB (CC BY 4.0), build 1.0.2.1.

local ROUTE = "route.txt"   -- shot <name> <settle s> <fly s> <ground z> <x y z pitch yaw> <x y z pitch yaw> [fov]
local STILL = 5             -- seconds the player must have stood still before the start
local EXIT = true           -- end the run when the route ends
local LOOK = 1.0            -- how hard the right stick is pushed (0: the view is left alone)

local PLAYER_PED_ID               = 0x6471F11FF69D8A77
local SET_ENTITY_COORDS_NO_OFFSET = 0x53E25C7ADC65CCAE
local SET_ENTITY_HEADING          = 0xBA3B9AE430D463F9
local SET_ENTITY_COLLISION        = 0xF6BAC47309907DF6
local SET_ENTITY_ALPHA            = 0xE2618458F20896D4
local SET_ENTITY_VISIBLE          = 0x37B27ED0E86B4B03
local FREEZE_ENTITY_POSITION      = 0x294E68AB82610485
local GET_GAMEPLAY_CAM_ROT        = 0xA7D6A859FDAD2D4A

local function say(...) leonida.log("BENCHMARK", ...) end

-- The route.
local shots, clock = {}, nil
local function group(name) return name:match("^(.*)%.[^.]*$") or name end
local function read_route()
  local text, why = leonida.read_file(ROUTE)
  if not text then return nil, why end
  for line in text:gmatch("[^\r\n]+") do
    local w = {}
    for word in line:gmatch("%S+") do w[#w + 1] = word end
    if w[1] == "time" then
      local h, m = math.tointeger(tonumber(w[2])), math.tointeger(tonumber(w[3]) or 0)
      if h and m and h >= 0 and h < 24 and m >= 0 and m < 60 then clock = { h, m } else say("time ignored:", line) end
    elseif w[1] == "shot" and #w >= 15 then
      local n = {}
      for i = 3, #w do n[i] = tonumber(w[i]) end
      local ok = true
      for i = 3, 15 do ok = ok and n[i] ~= nil end
      if ok and n[4] >= 0.02 and n[4] <= 600 and n[3] >= 0 and n[3] <= 600 then
        shots[#shots + 1] = {
          name = w[2], group = group(w[2]), settle = n[3], fly = n[4],
          from = { n[6], n[7], n[8], n[9], n[10] }, to = { n[11], n[12], n[13], n[14], n[15] },
        }
      end
    end
  end
  if #shots == 0 then return nil, "no shot in " .. ROUTE end
  return true
end

local function short(d) return (d + 540) % 360 - 180 end
local function along(shot, t)
  t = math.max(0, math.min(1, t))
  local out = {}
  for i = 1, 5 do
    local d = shot.to[i] - shot.from[i]
    if i == 5 then d = short(d) end
    out[i] = shot.from[i] + d * t
  end
  return out
end

-- The view: the further it is from the route's, the harder the stick is pushed, eased from one frame to the
-- next. Which way each axis turns the view is learnt from what the view does.
local aim = { sign = { -1, 1 }, wrong = { 0, 0 }, stick = { 0, 0 }, off = 0, count = 0 }
local REACH = { 50, 35 }
local function steer(now, want, counted)
  if aim.last then
    for a = 1, 2 do
      local pushed = aim.pushed[a]
      local moved = (a == 1 and short(now[a] - aim.last[a]) or now[a] - aim.last[a]) * aim.sign[a] * (pushed < 0 and -1 or 1)
      if math.abs(pushed) < 0.3 or moved > 0.05 then
        aim.wrong[a] = 0
      elseif moved < -0.05 then
        aim.wrong[a] = aim.wrong[a] + 1
        if aim.wrong[a] >= 6 then aim.sign[a], aim.wrong[a] = -aim.sign[a], 0 end
      end
    end
  end
  local off = { short(want[1] - now[1]), want[2] - now[2] }
  -- Counted while flying only: the settle before is the view catching up.
  if counted then aim.off, aim.count = aim.off + math.abs(off[1]), aim.count + 1 end
  for a = 1, 2 do
    local far = math.abs(off[a])
    local near = math.max(0, math.min(1, (far - 0.5) / 5.5))
    local push = near * near * (3 - 2 * near) * math.min(0.9, 0.2 + far / REACH[a])
    aim.stick[a] = 0.86 * aim.stick[a] + 0.14 * aim.sign[a] * (off[a] < 0 and -1 or 1) * push
  end
  aim.last, aim.pushed = now, { aim.stick[1], aim.stick[2] }
  return aim.stick[1], aim.stick[2]
end

-- What was measured: the time of each frame of each flight, in milliseconds.
local measures = {}
local function summary(ms)
  if #ms == 0 then return nil end
  local total, sorted = 0, {}
  for i, v in ipairs(ms) do total, sorted[i] = total + v, v end
  table.sort(sorted)
  local avg = total / #ms
  local p99 = sorted[math.max(1, math.min(#sorted, math.ceil(#sorted * 0.99)))]
  return { frames = #ms, avg_ms = avg, avg_fps = 1000 / avg, p99_ms = p99, low1_fps = 1000 / p99, worst_ms = sorted[#sorted] }
end
local function report(why)
  local lines = {
    "# leonida_benchmark: " .. ROUTE .. " (" .. #shots .. " shots), end: " .. why,
    "# fps = the frames a second the mod saw during each flight (settle time not counted)",
    string.format("%-22s %8s %8s %8s %9s %9s %9s", "flight", "frames", "avg fps", "avg ms", "1% low", "p99 ms", "worst ms"),
  }
  local all = {}
  local function row(name, ms)
    local s = summary(ms)
    if s then
      lines[#lines + 1] = string.format("%-22s %8d %8.1f %8.2f %9.1f %9.2f %9.2f",
        name, s.frames, s.avg_fps, s.avg_ms, s.low1_fps, s.p99_ms, s.worst_ms)
    end
  end
  for _, m in ipairs(measures) do
    row(m.name, m.ms)
    for _, v in ipairs(m.ms) do all[#all + 1] = v end
  end
  row("TOTAL", all)
  local text = table.concat(lines, "\n") .. "\n"
  leonida.write_file("report.txt", text)
  leonida.write_file(string.format("report-%d.txt", os.time()), text)
  return text
end

-- The natives asked for are done on the title's next update: what each batch was for, by its ticket.
local asked = {}
local function natives(what, list)
  local ticket, why = leonida.natives(list)
  if ticket then asked[ticket] = what else say("natives not asked", why) end
  return ticket
end

local state = "menu"
local BOOT, EVERY, HELD = 10, 10, 0.2
local pressed, release_at
local still_at, still_from
local me, view
local index, flying, phase_at, last_frame = 1, false, 0, nil

local function ghost(on)
  natives("ghost", {
    { SET_ENTITY_COLLISION, me[1], me[2], 0, on and 0 or 1, 0 },
    { SET_ENTITY_ALPHA, me[1], me[2], on and 0 or 255, 0 },
    { SET_ENTITY_VISIBLE, me[1], me[2], on and 0 or 1 },
    { FREEZE_ENTITY_POSITION, me[1], me[2], on and 1 or 0 },
  })
end

local function finish(why)
  state = "done"
  leonida.look(0, 0)
  if me then ghost(false) end
  leonida.game("god 0")
  if clock then leonida.game("pause 0") end
  say(report(why))
  if EXIT then leonida.exit(3) end
end

local function fly(now)
  -- Shots shorter than a frame: on to the one the time is in.
  while flying do
    local shot, nxt = shots[index], shots[index + 1]
    local follows = nxt and nxt.settle == 0 and nxt.group == shot.group
    if not follows or now - phase_at < shot.fly then break end
    phase_at, index = phase_at + shot.fly, index + 1
  end
  local shot = shots[index]
  local since = now - phase_at
  local place = shot.from
  if flying then
    if last_frame then
      local m = measures[#measures]
      m.ms[#m.ms + 1] = (now - last_frame) * 1000
    end
    last_frame = now
    place = along(shot, since / shot.fly)
  end
  local v0, v1 = leonida.vector_slots(place[1], place[2], place[3])
  natives("step", {
    { SET_ENTITY_COORDS_NO_OFFSET, me[1], me[2], v0, v1, 0, 0, 0, 0 },
    { SET_ENTITY_HEADING, me[1], me[2], leonida.f32_bits(place[5] % 360) },
    { GET_GAMEPLAY_CAM_ROT, 2 },
  })
  if view and LOOK > 0 then
    local x, y = steer(view, { place[5], place[4] }, flying)
    leonida.look(x * LOOK, y * LOOK)
  end
  if not flying and since >= shot.settle then
    flying, phase_at, last_frame = true, now, nil
    if not measures[#measures] or measures[#measures].name ~= shot.group then
      measures[#measures + 1] = { name = shot.group, ms = {} }
      say(shot.group .. " flies", string.format("shot %d of %d", index, #shots))
    end
  elseif flying and since >= shot.fly then
    local nxt = shots[index + 1]
    local goes_on = nxt and nxt.settle == 0
    local same = nxt and nxt.group == shot.group
    if not same then
      local s = summary(measures[#measures].ms)
      if s then
        say(shot.group .. " done", string.format("%.1f fps (1%% low %.1f), the view %.1f degrees off the route's on average",
          s.avg_fps, s.low1_fps, aim.count > 0 and aim.off / aim.count or -1))
      end
      aim.off, aim.count = 0, 0
    end
    index = index + 1
    if goes_on and same then
      phase_at = phase_at + shot.fly
      return
    end
    flying, phase_at = false, now
    if index > #shots then finish("done") end
  end
end

-- What the title answered, oldest first.
local function answers()
  for _, batch in ipairs(leonida.native_results()) do
    local what = asked[batch.id]
    asked[batch.id] = nil
    if what == "me" then
      local r = batch[1]
      if r and r[1] ~= 0 then
        me = { r[1], r[2] }
      else
        say("no player reference: the benchmark cannot run")
        state = "done"
      end
    elseif what == "step" then
      local r = batch[3]
      if r then
        local pitch, yaw = leonida.bits_f32(r[1]), leonida.bits_f32(r[2])
        -- In radians in this title.
        if pitch == pitch and yaw == yaw and math.abs(pitch) <= 7 and math.abs(yaw) <= 7 then
          view = { math.deg(yaw), math.deg(pitch) }
        end
      end
    end
  end
end

local ok, why = read_route()
if not ok then
  say("no route:", why)
  state = "done"
else
  say(string.format("%d shots in %s", #shots, ROUTE))
end

leonida.on("frame", function()
  if state == "done" then return end
  local now = leonida.time()
  answers()
  if state == "done" then return end
  if release_at and now >= release_at then
    leonida.release_keys()
    release_at = nil
  end
  if state == "menu" then
    local x, y, z = leonida.player_position()
    if x then
      if not release_at then
        state, still_at, still_from = "still", now, { x, y, z }
        say("in the world", string.format("t=%.1f", now))
      end
    elseif now >= BOOT and not release_at and (pressed == nil or now - pressed >= EVERY) then
      leonida.hold_keys({ "Enter" })
      release_at, pressed = now + HELD, now
    end
  elseif state == "still" then
    local x, y, z = leonida.player_position()
    if x then
      local d = math.sqrt((x - still_from[1]) ^ 2 + (y - still_from[2]) ^ 2 + (z - still_from[3]) ^ 2)
      if d > 1 then still_at, still_from = now, { x, y, z } end
      if now - still_at >= STILL then
        state = "start"
        leonida.game("god 1")
        if clock then
          leonida.game(string.format("time %d %d", clock[1], clock[2]))
          leonida.game("pause 1")
        end
        if not natives("me", { { PLAYER_PED_ID } }) then
          say("the player's reference cannot be asked for (LEONIDA_GAME_ACTIONS=1?): the benchmark cannot run")
          state = "done"
        end
      end
    end
  elseif state == "start" then
    if me then
      ghost(true)
      state, index, flying, phase_at = "fly", 1, false, now
      say("route started", string.format("%d shots", #shots))
    end
  elseif state == "fly" then
    fly(now)
  end
end)
