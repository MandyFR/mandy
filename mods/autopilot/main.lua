-- Autopilot: the title's own driving AI drives the player's vehicle.
--
-- The title's traffic and its mission drivers are driven by vehicle tasks (drive to a place, wander the
-- roads) that follow the title's road nodes, with a driving style and a cruise speed. This mod gives those
-- tasks to the player's own ped, so the car drives itself the way the title's drivers do.
--
--   F7   autopilot on / off (braking, S or the left trigger, hands the car back too)
--   F8   next destination: free roam / map waypoint / saved place / the places of places.txt
--   F6   next driving style: cautious / normal / aggressive
--   F4   the mod menu's page "Autopilot": the same, the vehicle to spawn, and the benchmark
--
-- config.txt sets what a run starts with, for runs with no person at the keys: skip the title's menus, spawn
-- a vehicle with the player at its wheel and its engine running, turn the autopilot on.
--
-- autopilot_benchmark (config.txt or the page): the player is moved to the start of circuit.txt, a vehicle is
-- spawned there with the player at its wheel, and the autopilot drives laps of the circuit, the same run every
-- time; the frame rate of each lap goes to benchmark-report.txt.

local PLAYER_PED_ID                    = 0x6471F11FF69D8A77
local GET_VEHICLE_PED_IS_USING         = 0xE5D157829F6B52FE  -- ped (2 slots), flag -> vehicle (2 slots)
local IS_WAYPOINT_ACTIVE               = 0x3954A11BDFD4E440
local GET_WAYPOINT_COORDS              = 0x3C0878C4D64CF2F8  -- -> vector
local TASK_VEHICLE_DRIVE_WANDER        = 0x62CC82FFB7FEBD6A  -- ped, vehicle, speed, style, flag
local TASK_VEHICLE_MISSION_COORS_TARGET = 0x88CE073C0F50DF55 -- ped, vehicle, place, mission, speed, style, reached, straight, flag
local TASK_VEHICLE_TEMP_ACTION         = 0x4CC61ED63BD62311  -- ped, vehicle, action, milliseconds
local SET_DRIVE_TASK_DRIVING_STYLE     = 0x827750982531E41C  -- ped, style
local SET_DRIVE_TASK_CRUISE_SPEED      = 0x82CE26F7A3647B42  -- ped, speed
local SET_DRIVER_ABILITY               = 0xFBD03A3C4E6A0057  -- ped, 0..1
local SET_DRIVER_AGGRESSIVENESS        = 0x35EFB1C358CE09F7  -- ped, 0..1
local SET_PED_KEEP_TASK                = 0xF043FD1068E2C789  -- ped, flag
local CLEAR_PED_TASKS                  = 0xE9500D321E10C3ED  -- ped, flag, flag
local CLEAR_AREA                     = 0x15882A4EC477D569  -- place, radius, flag
local GET_ENTITY_HEADING             = 0x91D0AAF83DCF226A  -- entity -> degrees
local GET_CLOSEST_VEHICLE              = 0xC9BAE7E4AD0BA2FC  -- place, radius, model (0: any), flags -> vehicle
local SET_PED_INTO_VEHICLE             = 0x61E3F9C208A4F29D  -- ped, vehicle, seat (-1: the driver's)
local SET_VEHICLE_ENGINE_ON            = 0x3465D18749B305EB  -- vehicle, on, at once, flag
local GET_CLOSEST_VEHICLE_NODE_WITH_HEADING = 0x34DBCCABDC3002B3 -- place, *place, *heading, node type, float, flag
local SET_ENTITY_COORDS_NO_OFFSET      = 0x53E25C7ADC65CCAE  -- entity, place, three flags, a float
local SET_ENTITY_HEADING               = 0xBA3B9AE430D463F9  -- entity, degrees
local GET_POSITION_BY_SIDE_OF_ROAD     = 0x737FF61BE90B904E  -- place, side, *place

local MISSION_GOTO = 4       -- the vehicle mission "go to these coordinates"
local ACTION_BRAKE = 1       -- the temporary action "brake"
local ARRIVED = 25           -- metres from the destination at which the drive ends
local PASSED = 35            -- metres from a checkpoint of the circuit at which the next one is aimed at
local POLL = 0.5             -- seconds between two looks at the title

-- Driving styles: the title's own style flags (what the driver stops for, avoids and obeys), the cruise
-- speed in metres a second, and the driver's ability and aggressiveness.
local STYLES = {
  { name = "Cautious",   flags = 786603,     speed = 12, ability = 1.0, aggressiveness = 0.0, wrong_way = 0 },
  { name = "Normal",     flags = 786603,     speed = 20, ability = 0.9, aggressiveness = 0.4, wrong_way = 0 },
  { name = "Aggressive", flags = 1074528293, speed = 36, ability = 1.0, aggressiveness = 1.0, wrong_way = 1 },
}

-- The vehicles to spawn: models seen to spawn in the title (1.0.2.1). Only these: asking the title's spawn
-- for a model it does not have ends the title.
-- `model` is the key the title knows the model by (MurmurHash3 x64 128, low half, of the lower-cased name): the
-- search for the spawned vehicle asks for that model only. Asked for any model, the title's search looks at every
-- vehicle around and crashes on some of them (a null it does not check, in its look at their seats).
local VEHICLES = {
  { key = "sultan",    name = "Sultan (car)",       command = "spawn sultan", model = 0x17e47fd641c94862 },
  { key = "buffalo",   name = "Buffalo (car)",      command = "spawn buffalo", model = 0x4a107770fe63d53a },
  { key = "dominator", name = "Dominator (car)",    command = "spawn dominator", model = 0x01a1ae9ab2380f78 },
  { key = "sanchez",   name = "Sanchez (dirt bike)", command = "spawn sanchez", model = 0x10d323d555ac74db },
}

-- config.txt: `name = value` lines, `#` for comments. What is not there keeps the value here.
local config = {
  skip_menus = false,          -- press Enter every 10 s until the player is in the world
  spawn_vehicle = false,       -- at the start: spawn `vehicle` on the nearest road, the player at its wheel, engine on
  vehicle = "sultan",          -- sultan | buffalo | dominator | sanchez
  start_on = false,            -- the autopilot on by itself once the player is in the world
  destination = "roam",        -- roam | waypoint | saved | the name of a place of places.txt
  style = "normal",            -- cautious | normal | aggressive
  autopilot_benchmark = false, -- at the start: the benchmark (laps of circuit.txt)
  benchmark_laps = 2,          -- how many laps the benchmark drives
  benchmark_exit = false,      -- end the title once the benchmark's report is written
}
local function lines_of(file)
  local out = {}
  for line in (leonida.read_file(file) or ""):gmatch("[^\r\n]+") do
    line = line:gsub("#.*", "")
    if line:match("%S") then out[#out + 1] = line end
  end
  return out
end
for _, line in ipairs(lines_of("config.txt")) do
  local name, value = line:match("^%s*([%w_]+)%s*=%s*(.-)%s*$")
  if name and config[name] ~= nil and value ~= "" then
    if type(config[name]) == "boolean" then
      config[name] = value == "true" or value == "1" or value == "on" or value == "yes"
    elseif type(config[name]) == "number" then
      config[name] = tonumber(value) or config[name]
    else
      config[name] = value:lower()
    end
  end
end

-- The vehicle: one of the list (another name is not tried: see above).
local vehicle_choice = 1
for i, v in ipairs(VEHICLES) do
  if v.key == config.vehicle then vehicle_choice = i end
end

-- The destinations: free roam, the map's waypoint, the place saved from the page (saved.txt), and the places
-- of places.txt (`name x y z` lines).
local function place_of(line)
  local name, x, y, z = line:match("^%s*(.-)%s+(-?[%d.]+)%s+(-?[%d.]+)%s+(-?[%d.]+)%s*$")
  x, y, z = tonumber(x), tonumber(y), tonumber(z)
  if x and y and z then return { x, y, z }, name end
end
local DESTINATIONS = {
  { key = "roam",     name = "Free roam",    mode = "roam" },
  { key = "waypoint", name = "Map waypoint", mode = "waypoint" },
  { key = "saved",    name = "Saved place",  mode = "place", place = place_of("saved " .. (leonida.read_file("saved.txt") or "")) },
}
for _, line in ipairs(lines_of("places.txt")) do
  local place, name = place_of(line)
  if place and name ~= "" and #DESTINATIONS < 40 then
    DESTINATIONS[#DESTINATIONS + 1] = { key = name:lower(), name = name, mode = "place", place = place }
  end
end

-- The benchmark's circuit: `start x y z heading`, then `point x y z` lines, a closed loop.
local circuit = { points = {} }
for _, line in ipairs(lines_of("circuit.txt")) do
  local what, x, y, z, heading = line:match("^%s*(%a+)%s+(-?[%d.]+)%s+(-?[%d.]+)%s+(-?[%d.]+)%s*(-?[%d.]*)")
  x, y, z = tonumber(x), tonumber(y), tonumber(z)
  if what == "start" and x then
    circuit.start = { x, y, z, tonumber(heading), clear = 15 }
  elseif what == "point" and x then
    circuit.points[#circuit.points + 1] = { x, y, z }
  end
end

-- start.txt (written by "Set the benchmark start here"): the place and heading the benchmark starts from,
-- in place of the circuit's own.
do
  local x, y, z, heading = (leonida.read_file("start.txt") or ""):match("(-?[%d.]+)%s+(-?[%d.]+)%s+(-?[%d.]+)%s+(-?[%d.]+)")
  if tonumber(x) and tonumber(heading) then
    circuit.start = { tonumber(x), tonumber(y), tonumber(z), tonumber(heading), clear = 15 }
  end
end
-- start-request.txt, not empty: the start is taken from where the player is when the mod loads.
local want_start = ((leonida.read_file("start-request.txt") or ""):match("%S")) ~= nil

local on, style, destination = false, 2, 1
for i, s in ipairs(STYLES) do
  if s.name:lower() == config.style then style = i end
end
for i, d in ipairs(DESTINATIONS) do
  if d.key == config.destination then destination = i end
end
local me, vehicle, waypoint = nil, nil, nil
local driving = nil          -- what the task given last was for: { vehicle, mode, x, y }
local bench = nil            -- the benchmark under way: { stage, next, lap, laps = {}, ms = {}, last }
local note, note_until = nil, 0
local asked, polled = {}, -10

local function say(...) leonida.log("AUTOPILOT", ...) end
local function tell(text, seconds)
  note, note_until = text, leonida.time() + (seconds or 4)
  say(text)
end

local function natives(what, list)
  local ok, why = leonida.natives(list)
  if ok then
    asked[#asked + 1] = what
  elseif not note then
    tell("Not available: " .. tostring(why), 8)
  end
  return ok
end

local function f(x) return leonida.f32_bits(x) end

-- The driver's settings.
local function tune(list)
  local s = STYLES[style]
  list[#list + 1] = { SET_DRIVER_ABILITY, me[1], me[2], f(s.ability) }
  list[#list + 1] = { SET_DRIVER_AGGRESSIVENESS, me[1], me[2], f(s.aggressiveness) }
  return s
end

-- Where the autopilot drives to now and what for; nil for free roam or when there is nowhere to go yet.
local function target()
  if bench then
    if bench.stage == "laps" then return circuit.points[bench.next], "circuit" end
    return nil, "circuit"
  end
  local d = DESTINATIONS[destination]
  if d.mode == "waypoint" then return waypoint, "waypoint" end
  if d.mode == "place" then return d.place, "place" end
  return nil, "roam"
end

local function drive()
  if not (me and vehicle) then return end
  local to, mode = target()
  if mode ~= "roam" and not to then return end
  local list = {}
  local s = tune(list)
  if to then
    local v0, v1 = leonida.vector_slots(to[1], to[2], to[3])
    -- A checkpoint of the circuit is driven through, not stopped at.
    local reached = mode == "circuit" and PASSED * 0.4 or ARRIVED * 0.5
    list[#list + 1] = { TASK_VEHICLE_MISSION_COORS_TARGET, me[1], me[2], vehicle[1], vehicle[2], v0, v1,
                        MISSION_GOTO, f(s.speed), s.flags, f(reached), f(20), s.wrong_way }
    driving = { vehicle = vehicle[2], mode = mode, x = to[1], y = to[2] }
  else
    list[#list + 1] = { TASK_VEHICLE_DRIVE_WANDER, me[1], me[2], vehicle[1], vehicle[2], f(s.speed), s.flags, 0 }
    driving = { vehicle = vehicle[2], mode = "roam" }
  end
  list[#list + 1] = { SET_PED_KEEP_TASK, me[1], me[2], 1 }
  natives("task", list)
end

local function release(brake)
  if me and driving then
    local list = { { CLEAR_PED_TASKS, me[1], me[2], 0, 0 } }
    if brake and vehicle then
      list[#list + 1] = { TASK_VEHICLE_TEMP_ACTION, me[1], me[2], vehicle[1], vehicle[2], ACTION_BRAKE, 2500 }
    end
    natives("release", list)
  end
  driving = nil
end

-- A vehicle for the player, on the road: the title is asked for the road node nearest to the player (the
-- nodes its own traffic drives on) and the player is moved there; the title's own spawn (the one its vehicle
-- cheats call) then puts a vehicle beside the player; the nearest vehicle is taken, the player put at its
-- wheel, its engine started, and the vehicle set on the node, facing the way the road goes. With `road`
-- given (the circuit's start) the player is moved there and no node is asked for.
local spawn = nil            -- { stage, at = when to go on, tries, road = { x, y, z, heading } }
local function spawn_vehicle(road)
  if spawn then return end
  local now = leonida.time()
  if road then
    -- The vehicle is made where the player stands and set on `road` with the player in it.
    spawn = { stage = "before", at = now, tries = 14, road = road }
  else
    spawn = { stage = "road", at = now, tries = 14 }
  end
  tell("Spawning a vehicle (" .. VEHICLES[vehicle_choice].name .. ")")
end

local function spawn_now()
  local ok, why = leonida.game(VEHICLES[vehicle_choice].command)
  if not ok then
    spawn = nil
    tell("No vehicle: " .. tostring(why), 8)
    return
  end
  spawn.stage, spawn.at, spawn.asked = "find", leonida.time() + 0.3, nil
end

-- The search for a vehicle. A vehicle's reference is two slots: the first is the same for every vehicle, the
-- second is the vehicle (it is what tells the spawned one from the one that was there).
local GET_CLOSEST = function(v0, v1, flags, radius) return { GET_CLOSEST_VEHICLE, v0, v1, f(radius or 30), VEHICLES[vehicle_choice].model, flags or 70 } end
local GET_HEADING = function() return { GET_ENTITY_HEADING, me[1], me[2] } end

local function spawn_step(now)
  if not spawn or now < spawn.at or spawn.asked then return end
  local x, y, z = leonida.player_position()
  if not (me and x) then
    spawn.at = now + 1
    return
  end
  local v0, v1 = leonida.vector_slots(x, y, z)
  if spawn.stage == "before" then
    -- The vehicle nearest now: the spawned one is another.
    spawn.asked = natives("before", { GET_CLOSEST(v0, v1), GET_CLOSEST(v0, v1), GET_HEADING() })
  elseif spawn.stage == "road" then
    -- The node's place goes to slots 0 to 3 of the scratch, its heading to slot 4.
    local place, heading = leonida.native_scratch(0), leonida.native_scratch(4)
    if not place then
      tell("No road lookup here: spawning where you stand", 6)
      return spawn_now()
    end
    spawn.from = { x, y, z }
    -- Asked three ways at once (any road, main roads only, the side of the road), each into its own slots:
    -- place at 0, 8 and 16, heading at 4 and 12.
    spawn.asked = natives("road", {
      GET_CLOSEST(v0, v1),
      GET_CLOSEST(v0, v1),
      GET_HEADING(),
      { GET_CLOSEST_VEHICLE_NODE_WITH_HEADING, v0, v1, place, heading, 1, f(3), 0 },
      { GET_CLOSEST_VEHICLE_NODE_WITH_HEADING, v0, v1, leonida.native_scratch(8), leonida.native_scratch(12), 0, f(3), 0 },
      { GET_POSITION_BY_SIDE_OF_ROAD, v0, v1, 0, leonida.native_scratch(16) },
    })
  elseif spawn.stage == "find" then
    local list = { GET_CLOSEST(v0, v1) }
    spawn.asked = natives("closest", list)
  end
end

-- What was there before the spawn (the nearest vehicles by both searches, the one the player is in) and the
-- way the player faces: the first three answers of the batch.
local function before_spawn(batch)
  spawn.old = {}
  for i = 1, 2 do
    if batch[i] and batch[i][1] ~= 0 then spawn.old[batch[i][2]] = true end
  end
  if vehicle then spawn.old[vehicle[2]] = true end
  spawn.heading = batch[3] and leonida.bits_f32(batch[3][1]) or nil
end

-- The node the title found: a vector written as three floats, either one after the other or one a slot.
local function road_found(batch)
  if not spawn then return end
  spawn.asked = nil
  local raw, from = batch.scratch, spawn.from
  local road = nil
  before_spawn(batch)
  for _ = 1, 3 do table.remove(batch, 1) end
  say(string.format("road lookup from %.1f %.1f %.1f, scratch %s", from[1], from[2], from[3], raw and #raw or "none"))
  if raw then
    local function hex(i) return string.format("%x", raw[i]) end
    for way = 1, 3 do
      local at = (way - 1) * 8
      local answer = batch[way]
      say(string.format("road lookup %d: answer %s, slots %s %s %s %s, heading %s", way,
        answer and string.format("%x", answer[1]) or "none", hex(at + 1), hex(at + 2), hex(at + 3), hex(at + 4),
        hex(at + 5)))
      local packed = { leonida.bits_f32(raw[at + 1]), leonida.bits_f32(raw[at + 1], true), leonida.bits_f32(raw[at + 2]) }
      local padded = { leonida.bits_f32(raw[at + 1]), leonida.bits_f32(raw[at + 2]), leonida.bits_f32(raw[at + 3]) }
      for _, p in ipairs({ packed, padded }) do
        local near = p[1] == p[1] and p[2] == p[2] and p[3] == p[3]
          and math.abs(p[1] - from[1]) < 400 and math.abs(p[2] - from[2]) < 400 and math.abs(p[3] - from[3]) < 100
          and (math.abs(p[1]) > 0.01 or math.abs(p[2]) > 0.01)
        if near and not road then
          local heading = way < 3 and leonida.bits_f32(raw[at + 5]) or nil
          road = { p[1], p[2], p[3], heading }
        end
      end
    end
  end
  if road then
    spawn.road = road
    local v0, v1 = leonida.vector_slots(road[1], road[2], road[3] + 1)
    natives("move", { { SET_ENTITY_COORDS_NO_OFFSET, me[1], me[2], v0, v1, 0, 0, 0, 0 } })
    say(string.format("the nearest road: %.1f %.1f %.1f, heading %s", road[1], road[2], road[3], tostring(road[4])))
  else
    tell("No road found nearby: spawning where you stand", 6)
  end
  spawn_now()
end

local function take_spawned(batch)
  if not spawn then return end
  spawn.asked = nil
  -- The first vehicle found that was not the nearest one before the spawn; that one only when nothing else
  -- comes.
  local found, fallback, seen = nil, nil, {}
  for i = 1, #batch do
    local v = batch[i]
    seen[i] = v and string.format("%x", v[2] or 0) or "-"
    if v and v[1] ~= 0 then
      if not (spawn.old and spawn.old[v[2]]) then found = found or v else fallback = fallback or v end
    end
  end
  if not spawn.logged or not found ~= not spawn.logged_found then
    local old = {}
    for ref in pairs(spawn.old or {}) do old[#old + 1] = string.format("%x", ref) end
    say("spawn: before " .. table.concat(old, " ") .. ", found " .. table.concat(seen, " "))
    spawn.logged, spawn.logged_found = true, found
  end
  if not found and spawn.tries <= 1 then found = fallback end
  if me and found then
    local list = {
      { SET_PED_INTO_VEHICLE, me[1], me[2], found[1], found[2], -1 },
      { SET_VEHICLE_ENGINE_ON, found[1], found[2], 1, 1, 0 },
    }
    local road = spawn.road
    if road then
      local v0, v1 = leonida.vector_slots(road[1], road[2], road[3] + 1)
      if road.clear then list[#list + 1] = { CLEAR_AREA, v0, v1, f(road.clear), 0 } end
      list[#list + 1] = { SET_ENTITY_COORDS_NO_OFFSET, found[1], found[2], v0, v1, 0, 0, 0, 0 }
      if road[4] and road[4] == road[4] then
        list[#list + 1] = { SET_ENTITY_HEADING, found[1], found[2], f(road[4] % 360) }
      end
    end
    natives("enter", list)
    spawn = nil
    tell(road and "At the wheel, on the road, engine on" or "At the wheel, engine on")
  else
    spawn.tries = spawn.tries - 1
    spawn.at = leonida.time() + 0.25
    if spawn.tries <= 0 then
      spawn = nil
      tell("No vehicle was found after the spawn", 8)
    end
  end
end

local toggle_on, toggle_bench, choice_style, choice_destination

local function set_on(value, why)
  if on == value then return end
  on = value
  if toggle_on then toggle_on:set(on) end
  if on then
    polled = -10
    tell("Autopilot on")
  else
    release(false)
    tell(why or "Autopilot off")
  end
end

local function set_destination(value)
  value = math.max(1, math.min(#DESTINATIONS, math.floor(value + 0.5)))
  if destination == value then return end
  destination = value
  if choice_destination then choice_destination:set(destination) end
  tell("Destination: " .. DESTINATIONS[destination].name)
  if on and not bench then release(false) end
end

local function set_style(value)
  value = math.max(1, math.min(#STYLES, math.floor(value + 0.5)))
  if style == value then return end
  style = value
  if choice_style then choice_style:set(style) end
  tell("Driving style: " .. STYLES[style].name)
  -- A running task takes the new style and speed as it goes.
  if on and me and driving then
    local list = {}
    local s = tune(list)
    list[#list + 1] = { SET_DRIVE_TASK_DRIVING_STYLE, me[1], me[2], s.flags }
    list[#list + 1] = { SET_DRIVE_TASK_CRUISE_SPEED, me[1], me[2], f(s.speed) }
    natives("tune", list)
  end
end

-- The place the player is at, kept as the destination "Saved place" (saved.txt, so it is there next time).
local function save_place()
  local x, y, z = leonida.player_position()
  if not x then return tell("No place to save yet") end
  DESTINATIONS[3].place = { x, y, z }
  leonida.write_file("saved.txt", string.format("%.2f %.2f %.2f\n", x, y, z))
  tell(string.format("Saved place: %.0f %.0f %.0f", x, y, z))
end

-- The benchmark: to the circuit's start with a spawned vehicle, then laps, the frame times of each kept.
local function stats(ms)
  if #ms == 0 then return nil end
  local total, sorted = 0, {}
  for i, v in ipairs(ms) do total, sorted[i] = total + v, v end
  table.sort(sorted)
  local avg = total / #ms
  local p99 = sorted[math.max(1, math.min(#sorted, math.ceil(#sorted * 0.99)))]
  return { frames = #ms, seconds = total / 1000, avg_fps = 1000 / avg, low1_fps = 1000 / p99, worst_ms = sorted[#sorted] }
end

local function bench_report(done)
  local out = {
    "# autopilot benchmark: laps of circuit.txt driven by the title's own driving AI",
    string.format("# vehicle %s, driving style %s, %d checkpoints a lap", VEHICLES[vehicle_choice].name,
      STYLES[style].name, #circuit.points),
    string.format("%-8s %9s %8s %8s %8s %9s", "lap", "seconds", "frames", "avg fps", "1% low", "worst ms"),
  }
  for i, s in ipairs(bench.laps) do
    out[#out + 1] = string.format("%-8d %9.1f %8d %8.1f %8.1f %9.1f", i, s.seconds, s.frames, s.avg_fps, s.low1_fps, s.worst_ms)
  end
  if not done then out[#out + 1] = "# stopped before the last lap" end
  local text = table.concat(out, "\n") .. "\n"
  leonida.write_file("benchmark-report.txt", text)
  leonida.write_file(string.format("benchmark-report-%d.txt", os.time()), text)
end

local function bench_stop(why, done)
  if not bench then return end
  if #bench.laps > 0 then bench_report(done) end
  bench = nil
  if toggle_bench then toggle_bench:set(false) end
  if on then set_on(false, why) else tell(why) end
  if done and config.benchmark_exit then leonida.exit(3) end
end

local function bench_start()
  if bench then return end
  if not circuit.start or #circuit.points < 3 then
    if toggle_bench then toggle_bench:set(false) end
    return tell("No circuit: circuit.txt is missing or empty", 8)
  end
  release(false)
  bench = { stage = "spawn", next = 1, lap = 1, laps = {}, ms = {} }
  if toggle_bench then toggle_bench:set(true) end
  spawn = nil
  spawn_vehicle(circuit.start)
end

local function bench_think()
  if bench.stage == "spawn" then
    if spawn then return "Benchmark: getting the vehicle ready" end
    -- Two looks after the spawn: the vehicle the title names is the new one by then.
    bench.settled = (bench.settled or 0) + 1
    if bench.settled < 3 then return "Benchmark: getting in" end
    if not vehicle then
      -- The spawn is over: at the wheel on the next look, or it failed.
      bench.waited = (bench.waited or 0) + 1
      if bench.waited > 12 then bench_stop("Benchmark stopped: no vehicle") end
      return "Benchmark: getting in"
    end
    bench.stage, bench.ms, bench.last = "laps", {}, nil
    set_on(true)
    tell("Benchmark: lap 1 of " .. config.benchmark_laps)
  end
  if not vehicle then
    bench_stop("Benchmark stopped: out of the vehicle")
    return "Off"
  end
  local to = circuit.points[bench.next]
  local x, y = leonida.player_position()
  local far = x and math.sqrt((x - to[1]) ^ 2 + (y - to[2]) ^ 2) or nil
  if far and far < PASSED then
    bench.next = bench.next + 1
    if bench.next > #circuit.points then
      bench.next = 1
      bench.laps[#bench.laps + 1] = stats(bench.ms)
      bench.ms = {}
      local s = bench.laps[#bench.laps]
      if s then tell(string.format("Lap %d: %.1f fps, 1%% low %.1f", bench.lap, s.avg_fps, s.low1_fps), 8) end
      bench.lap = bench.lap + 1
      if bench.lap > config.benchmark_laps then
        release(true)
        bench_stop("Benchmark done: benchmark-report.txt", true)
        return "Off"
      end
    end
    drive()
  elseif not driving or driving.mode ~= "circuit" or driving.vehicle ~= vehicle[2] then
    drive()
  end
  return string.format("Benchmark lap %d/%d, checkpoint %d/%d", bench.lap, config.benchmark_laps, bench.next, #circuit.points)
end

-- What the title answered to the looks, oldest first.
local function answers()
  for _, batch in ipairs(leonida.native_results()) do
    local what = table.remove(asked, 1)
    if what == "look" then
      local ped, active, place, using = batch[1], batch[2], batch[3], batch[4]
      me = ped and ped[1] ~= 0 and { ped[1], ped[2] } or nil
      waypoint = nil
      if active and (active[1] & 0xFF) ~= 0 and place then
        local x, y, z = leonida.bits_f32(place[1]), leonida.bits_f32(place[1], true), leonida.bits_f32(place[2])
        if x == x and y == y and z == z and (x ~= 0 or y ~= 0) then waypoint = { x, y, z } end
      end
      if using ~= nil then
        vehicle = using and using[1] ~= 0 and { using[1], using[2] } or nil
      end
    elseif what == "start" then
      local x, y, z = leonida.player_position()
      local heading = batch[1] and leonida.bits_f32(batch[1][1]) or nil
      if x and heading and heading == heading then
        -- In a vehicle the player's place is the seat's: the start is the ground under it, about.
        local ground = vehicle and z - 0.5 or z - 1
        circuit.start = { x, y, ground, heading % 360, clear = 15 }
        leonida.write_file("start.txt", string.format("%.2f %.2f %.2f %.1f\n", x, y, ground, heading % 360))
        leonida.write_file("start-request.txt", "")
        tell(string.format("Benchmark start: %.0f %.0f %.0f, heading %.0f", x, y, ground, heading % 360), 6)
      else
        tell("The benchmark start was not saved: no heading from the title", 6)
      end
    elseif what == "closest" then
      take_spawned(batch)
    elseif what == "before" then
      if spawn then
        before_spawn(batch)
        spawn_now()
      end
    elseif what == "road" then
      road_found(batch)
    end
  end
end

local function look()
  local list = { { PLAYER_PED_ID }, { IS_WAYPOINT_ACTIVE }, { GET_WAYPOINT_COORDS } }
  if me then list[#list + 1] = { GET_VEHICLE_PED_IS_USING, me[1], me[2], 0 } end
  natives("look", list)
end

-- What the autopilot is doing, for the indicator.
local status = "Off"
local function think()
  if not me then
    status = "Waiting for the player"
    return
  end
  if not vehicle then
    driving = nil
    status = "Get in a vehicle"
    return
  end
  local to, mode = target()
  if mode == "roam" then
    if not driving or driving.mode ~= "roam" or driving.vehicle ~= vehicle[2] then drive() end
    status = "Free roam"
    return
  end
  local name = mode == "waypoint" and "the waypoint" or DESTINATIONS[destination].name
  if not to then
    if driving then
      release(true)
      tell("Arrived: the waypoint is gone")
    end
    status = mode == "waypoint" and "Set a waypoint on the map" or "Save a place first (F4, Autopilot)"
    return
  end
  local x, y = leonida.player_position()
  local far = x and math.sqrt((x - to[1]) ^ 2 + (y - to[2]) ^ 2) or nil
  if far and far < ARRIVED then
    if driving then
      release(true)
      tell("Arrived")
    end
    status = "Arrived"
    return
  end
  local moved = driving and driving.mode == mode and math.abs(driving.x - to[1]) + math.abs(driving.y - to[2]) > 5
  if not driving or driving.mode ~= mode or driving.vehicle ~= vehicle[2] or moved then drive() end
  status = far and string.format("To %s, %.0f m", name, far) or ("To " .. name)
end

local function braking()
  if leonida.key_down("S") then return true end
  local pad = leonida.pad()
  return pad and pad.connected and (pad.lt or 0) > 0.6
end

-- The run with no person at the keys (config.txt): the menus, then the vehicle, then the autopilot.
local BOOT, EVERY, HELD = 10, 10, 0.2
local pressed, release_at, in_world, started = nil, nil, nil, false
local function unattended(now)
  if release_at and now >= release_at then
    leonida.release_keys()
    release_at = nil
  end
  if started then return end
  local x = leonida.player_position()
  if not x then
    if config.skip_menus and now >= BOOT and not release_at and (pressed == nil or now - pressed >= EVERY) then
      leonida.hold_keys({ "Enter" })
      release_at, pressed = now + HELD, now
    end
    return
  end
  in_world = in_world or now
  -- A few seconds in the world first: the player stands, the roads around are loaded.
  if release_at or now - in_world < 5 then return end
  started = true
  if config.autopilot_benchmark then
    bench_start()
  else
    if config.spawn_vehicle then spawn_vehicle() end
    if config.start_on then set_on(true) end
  end
end

leonida.on("frame", function()
  local now = leonida.time()
  answers()
  if config.skip_menus or config.spawn_vehicle or config.start_on or config.autopilot_benchmark then unattended(now) end
  spawn_step(now)
  -- The benchmark's start asked for: once the player's reference is known, its heading is asked of the title.
  if want_start and leonida.player_position() then
    if not me then
      if now - polled >= POLL then polled = now; look() end
    else
      want_start = false
      natives("start", { { GET_ENTITY_HEADING, me[1], me[2] } })
    end
  end
  if bench and bench.stage == "laps" then
    if bench.last and now > bench.last then bench.ms[#bench.ms + 1] = (now - bench.last) * 1000 end
    bench.last = now
  end
  if on and driving and braking() then
    if bench then bench_stop("Benchmark stopped: you braked") else set_on(false, "Autopilot off: you braked") end
  elseif (on or spawn or bench) and now - polled >= POLL then
    polled = now
    if bench then
      status = bench_think()
    elseif on then
      think()
    end
    look()
  end
  -- The indicator: a panel against the top edge, in the middle of the picture (1920 wide), with a light that
  -- is green when the autopilot drives and grey when it is off, and a line of the same colour under it.
  local busy = on or bench ~= nil
  local head = bench and "AUTOPILOT  BENCHMARK" or (on and "AUTOPILOT  ON" or "AUTOPILOT  OFF")
  local detail = busy and (status .. "   |   " .. STYLES[style].name) or "F7 to turn on"
  local wide = math.max(420, 15 * (#head + #detail) + 120)
  local left = (1920 - wide) / 2
  local accent = busy and { 70, 220, 110, 255 } or { 150, 150, 150, 255 }
  leonida.rect(left, 0, wide, 52, { 12, 14, 18, 215 })
  leonida.rect(left, 52, wide, 4, accent)
  leonida.rect(left + 22, 18, 16, 16, accent)
  leonida.text(left + 52, 11, head, { size = 26, color = busy and "#5BE584" or "#C8C8C8" })
  leonida.text(left + 52 + 15 * #head + 28, 14, detail, { size = 22, color = "#FFFFFF" })
  if note and now < note_until then
    local w = math.max(300, 12 * #note + 48)
    leonida.rect((1920 - w) / 2, 62, w, 38, { 12, 14, 18, 200 })
    leonida.text((1920 - w) / 2 + 24, 69, note, { size = 20, color = "#FFE08A" })
  end
end)

local function names(list)
  local out = {}
  for i, item in ipairs(list) do out[i] = item.name end
  return out
end

local page = leonida.menu.page("Autopilot")
toggle_on = page:toggle("Autopilot", on, function(value)
  if bench and not value then bench_stop("Benchmark stopped") else set_on(value) end
end,
  "The title's own driving AI drives your vehicle (F7 too). Braking hands the car back to you.")
-- page:choice is newer than the mod menu itself: without it the keys still step through the lists.
if page.choice then
  choice_destination = page:choice("Destination", names(DESTINATIONS), destination, function(i) set_destination(i) end,
    "Free roam wanders the roads; the others drive there and stop. places.txt adds places of your own (F8 too).")
  choice_style = page:choice("Driving style", names(STYLES), style, function(i) set_style(i) end,
    "Cautious about 45 km/h, Normal 70, Aggressive 130 and through the traffic (F6 too).")
  page:choice("Vehicle to spawn", names(VEHICLES), vehicle_choice, function(i)
    vehicle_choice = i
    tell("Vehicle to spawn: " .. VEHICLES[i].name)
  end, "Only chooses the vehicle: \"Spawn a vehicle and get in\" and the benchmark make it.")
end
page:action("Save this place as a destination", function() save_place() end,
  "Remembers where you are as the destination \"Saved place\".")
page:action("Spawn a vehicle and get in", function() spawn_vehicle() end,
  "Moves you to the nearest road, spawns the vehicle chosen above, puts you at its wheel, engine on.")
page:action("Set the benchmark start here", function() want_start = true end,
  "The benchmark will start from where you are now, facing the way you face (start.txt).")
toggle_bench = page:toggle("Autopilot benchmark", false, function(value)
  if value then bench_start() else bench_stop("Benchmark stopped") end
end, "Moves you to the start of the circuit in a spawned vehicle and drives laps of it: the same run every time. The frame rate of each lap goes to benchmark-report.txt.")

leonida.on("key", function(key, down)
  if not down then return end
  if key == "F7" then
    if bench then bench_stop("Benchmark stopped") else set_on(not on) end
  elseif key == "F8" then
    set_destination(destination % #DESTINATIONS + 1)
  elseif key == "F6" then
    set_style(style % #STYLES + 1)
  end
end)

say("loaded: F7 on/off, F8 destination, F6 driving style")
