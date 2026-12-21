-- leonida_gunfight: a gunfight with the police at one place, and the slow frames it gives.
--
-- With no person at the keys: it goes through the title's menus (Enter every 10 s until the player is in the
-- world), waits for the player to stand still, goes to place.txt when there is one ("x y z"), sets the hour and
-- the weather, then measures two phases from the same place: "calm" (no police) and "fight" (a wanted level kept
-- up, the player firing in bursts and taking no damage). It writes report.txt in this folder and ends the run.
--
-- What the police do is the title's own and differs from one run to the next: compare several runs of each side,
-- and the fight with the calm of the same run.
--
-- Needs LEONIDA_GAME_ACTIONS=1 (leonida.game, leonida.natives, leonida.exit).
-- Natives by their hashes: modpapi/scripthook-vi NativeDB (CC BY 4.0), build 1.0.2.1.

local WORLD = 600            -- seconds the player has to be in the world, or the run ends
local STILL = 5              -- seconds the player must have stood still before the start
local SETTLE = 20            -- after the place, the hour and the weather, before the calm: streaming ends
local CALM = 60              -- seconds measured without police
local ARRIVE = 20            -- after the wanted level is asked, before the fight is measured
local FIGHT = 180            -- seconds measured with police
local WANTED = 4             -- the wanted level, asked again every KEEP seconds
local KEEP = 5
local FIRE, REST = 2, 1      -- the trigger's burst and the pause after it, in seconds
local TRIGGER = "X"          -- the key of shoot_key (its default)
local RIFLES = {              -- the first of them carried is taken in hand
  { "carbine_default", 0x298D4E30 },
  { "battle_default", 0xD20C3144 },
  { "bullpup_default", 0x1CDD313E },
  { "assault_short", 0x01B42DD9 },
  { "assault_default", 0x5DD5E66D },
  { "special_default", 0xB371B958 },
}
local CLOCK = "12 0"         -- held there
local WEATHER = "1"          -- its number, as in the weather command
local EXIT = true            -- end the run when the fight ends

local PLAYER_PED_ID          = 0x6471F11FF69D8A77
local HAS_PED_GOT_WEAPON     = 0x770BD74372134FD0
local SET_CURRENT_PED_WEAPON = 0xAB6883F352096D4D

local function say(...) leonida.log("GUNFIGHT", ...) end

-- A command the game refuses is said once: the run goes on, and its log tells what the scene lacked.
local refused = {}
local function game(command)
  local ok, why = leonida.game(command)
  if not ok and not refused[command] then
    refused[command] = true
    say("refused:", command, why)
  end
  return ok
end

-- The natives asked for are done on the title's next update: what each batch was for, by its ticket.
local asked, me, rifle = {}, nil, nil
local function natives(what, list)
  local ticket, why = leonida.natives(list)
  if ticket then asked[ticket] = what else say("refused: natives", what, why) end
end
local function in_hand()
  if me and rifle then natives("hand", { { SET_CURRENT_PED_WEAPON, me[1], me[2], rifle[2], 1, 0, 0, 0, 0 } }) end
end
local function answers()
  for _, batch in ipairs(leonida.native_results() or {}) do
    local what = asked[batch.id]
    asked[batch.id] = nil
    if what == "me" and batch[1] and batch[1][1] ~= 0 then
      me = { batch[1][1], batch[1][2] }
      local list = {}
      for i, r in ipairs(RIFLES) do list[i] = { HAS_PED_GOT_WEAPON, me[1], me[2], r[2], 0, 0 } end
      natives("rifles", list)
    elseif what == "rifles" then
      for i, r in ipairs(RIFLES) do
        if not rifle and batch[i] and batch[i][1] & 0xff ~= 0 then rifle = r end
      end
      say("rifle:", rifle and rifle[1] or "none carried, the weapon in hand is kept")
      in_hand()
    end
  end
end

local place = {}
for v in (leonida.read_file("place.txt") or ""):gmatch("%S+") do place[#place + 1] = tonumber(v) end

-- The time of each frame of each phase, in milliseconds. A frame event can stand for several presents when the
-- mods' thread is late: each then counts for its share, and they are told apart as "merged".
local phases = {}
local function phase(name) phases[#phases + 1] = { name = name, ms = {}, merged = 0 } end
local last_time, last_frame
local function measure(now)
  local frame, m = leonida.frame(), phases[#phases]
  if last_time then
    local n = math.max(1, frame - last_frame)
    if n > 1 then m.merged = m.merged + n - 1 end
    for _ = 1, n do m.ms[#m.ms + 1] = (now - last_time) * 1000 / n end
  end
  last_time, last_frame = now, frame
end

local function summary(ms)
  if #ms == 0 then return nil end
  local total, sorted = 0, {}
  for i, v in ipairs(ms) do total, sorted[i] = total + v, v end
  table.sort(sorted)
  local function rank(p) return sorted[math.max(1, math.min(#sorted, math.ceil(#sorted * p)))] end
  -- Slow for this card: over twice the phase's own median, whatever its frame rate.
  local median, minutes = rank(0.5), total / 60000
  local function over(limit)
    local n = 0
    while n < #sorted and sorted[#sorted - n] > limit do n = n + 1 end
    return n / minutes
  end
  return {
    fps = 1000 * #ms / total, median = median, p99 = rank(0.99), p999 = rank(0.999), worst = sorted[#sorted],
    slow = over(2 * median), over50 = over(50), over100 = over(100),
  }
end

local function report(why)
  local lines = {
    "# leonida_gunfight: end: " .. why,
    "# ms of the frames the mod saw; >2xmed: frames over twice the median, >50 and >100: over that many ms, a minute",
    "# rifle: " .. (rifle and rifle[1] or "none"),
    string.format("%-8s %8s %8s %8s %8s %8s %8s %10s %8s %8s %8s",
      "phase", "frames", "avg fps", "median", "p99", "p99.9", "worst", ">2xmed/min", ">50/min", ">100/min", "merged"),
  }
  for _, m in ipairs(phases) do
    local s = summary(m.ms)
    if s then
      lines[#lines + 1] = string.format("%-8s %8d %8.1f %8.2f %8.2f %8.2f %8.2f %10.1f %8.1f %8.1f %8d",
        m.name, #m.ms, s.fps, s.median, s.p99, s.p999, s.worst, s.slow, s.over50, s.over100, m.merged)
    end
  end
  local text = table.concat(lines, "\n") .. "\n"
  leonida.write_file("report.txt", text)
  leonida.write_file(string.format("report-%d.txt", os.time()), text)
  return text
end

local state, since = "menu", 0
local pressed, release_at
local still_from
local wanted_at, firing, fire_at, me_asked

local function go(to, now)
  state, since = to, now
  last_time, last_frame = nil, nil
  say(to, string.format("t=%.1f", now))
end

local function finish(why, now)
  leonida.release_keys()
  game("wanted 0")
  game("toggle weapons.infinite_ammo 0")
  game("toggle player.no_ragdoll 0")
  game("god 0")
  game("pause 0")
  go("done", now)
  say(report(why))
  if EXIT then leonida.exit(3) end
end

-- The police kept coming, and the trigger pulled in bursts.
local function fight(now)
  if not wanted_at or now - wanted_at >= KEEP then
    wanted_at = now
    game("wanted " .. WANTED)
  end
  if not fire_at or now - fire_at >= (firing and FIRE or REST) then
    firing, fire_at = not firing, now
    if firing then leonida.hold_keys({ TRIGGER }) else leonida.release_keys() end
  end
end

leonida.on("frame", function()
  if state == "done" then return end
  local now = leonida.time()
  answers()
  local x, y, z = leonida.player_position()
  if state == "menu" then
    if release_at and now >= release_at then
      leonida.release_keys()
      release_at = nil
    end
    if now >= WORLD and not x then
      finish("the player never was in the world", now)
    elseif x then
      if not release_at then
        still_from = { x, y, z }
        go("still", now)
      end
    elseif now >= 10 and not release_at and (not pressed or now - pressed >= 10) then
      leonida.hold_keys({ "Enter" })
      release_at, pressed = now + 0.2, now
    end
  elseif state == "still" then
    if x then
      local d = math.sqrt((x - still_from[1]) ^ 2 + (y - still_from[2]) ^ 2 + (z - still_from[3]) ^ 2)
      if d > 1 then since, still_from = now, { x, y, z } end
    end
    if now - since >= STILL then
      if #place >= 3 then
        local ok, why = leonida.teleport(place[1], place[2], place[3], 1)
        if not ok then say("refused: teleport", why) end
      end
      game("god 1")
      game("toggle player.no_ragdoll 1")
      game("wanted 0")
      game("time " .. CLOCK)
      game("pause 1")
      game("weather " .. WEATHER)
      game("toggle weapons.infinite_ammo 1")
      game("action weapons.all")
      go("settle", now)
    end
  elseif state == "settle" then
    -- A moment after the weapons are given: which of them the inventory took.
    if not me_asked and now - since >= 3 then
      me_asked = true
      natives("me", { { PLAYER_PED_ID } })
    end
    if now - since >= SETTLE then
      phase("calm")
      go("calm", now)
    end
  elseif state == "calm" then
    measure(now)
    if now - since >= CALM then
      in_hand()
      go("arrive", now)
    end
  elseif state == "arrive" then
    fight(now)
    if now - since >= ARRIVE then
      phase("fight")
      go("fight", now)
    end
  elseif state == "fight" then
    fight(now)
    measure(now)
    if now - since >= FIGHT then finish("done", now) end
  end
end)

say(#place >= 3 and string.format("place %.1f %.1f %.1f", place[1], place[2], place[3]) or "no place.txt: where the save is")
