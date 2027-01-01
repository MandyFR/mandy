-- Autopilot: the title's own driving AI drives the player's vehicle.
--
-- The title's traffic and its mission drivers are driven by vehicle tasks (drive to a place, wander the
-- roads) that follow the title's road nodes, with a driving style and a cruise speed. This mod gives those
-- tasks to the player's own ped, so the car drives itself the way the title's drivers do.
--
--   F4   Vehicles, Autopilot: on / off, the destination, the driving style and the top speed
--        (braking, S or the left trigger, hands the car back too)
-- No key of its own: the runtime's are F1 and F3 to F8 (F7 is the first-person view). `key` in config.txt gives it one.
--
-- config.txt sets what a run starts with, for runs with no person at the keys: skip the title's menus, spawn
-- a vehicle with the player at its wheel and its engine running, turn the autopilot on.
--
-- autopilot_benchmark (config.txt): the player is moved to the start of circuit.txt, a vehicle is
-- spawned there with the player at its wheel, and the autopilot drives laps of the circuit, the same run every
-- time; the frame rate of each lap goes to benchmark-report.txt.

-- Natives by their hashes: modpapi/scripthook-vi NativeDB (CC BY 4.0), build 1.0.2.1.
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
-- CLEAR_AREA's flag: 0 clears nothing; this one removed the vehicles within the radius (NativeDB, run 54).
local CLEAR_FLAG                     = 0x0B5C0583
local GET_ENTITY_HEADING             = 0x91D0AAF83DCF226A  -- entity -> degrees
local SET_PED_INTO_VEHICLE             = 0x61E3F9C208A4F29D  -- ped, vehicle, seat (-1: the driver's)
local SET_VEHICLE_ENGINE_ON            = 0x3465D18749B305EB  -- vehicle, on, at once, flag
local GET_CLOSEST_VEHICLE_NODE_WITH_HEADING = 0x34DBCCABDC3002B3 -- place, *place, *heading, node type, float, flag
local SET_ENTITY_COORDS_NO_OFFSET      = 0x53E25C7ADC65CCAE  -- entity, place, three flags, a float
local SET_ENTITY_HEADING               = 0xBA3B9AE430D463F9  -- entity, degrees
local GET_POSITION_BY_SIDE_OF_ROAD     = 0x737FF61BE90B904E  -- place, side, *place
local IS_GAMEPLAY_CAM_RENDERING        = 0xB7CB1BED799F158E  -- -> flag
local IS_SCREEN_FADED_IN               = 0x0430B50DC8065BD9  -- -> flag
local IS_PLAYER_SWITCH_IN_PROGRESS     = 0xAD6886E212DF34E0  -- -> flag
-- The benchmark's options (no_damages, infinite_fuel, no_npc).
local SET_ENTITY_INVINCIBLE            = 0x3BD903475A3C78C9  -- entity, flag
local SET_ENTITY_CAN_BE_DAMAGED        = 0x46F179E0F2F92ADD  -- entity, flag
local SET_VEHICLE_CAN_BE_VISIBLY_DAMAGED = 0x17EEABE3B407ECE5 -- vehicle, flag
local SET_VEHICLE_TYRES_CAN_BURST      = 0xCAEF901A142F5B16  -- vehicle, flag
local SET_VEHICLE_WHEELS_CAN_BREAK     = 0xFD8A04887C6EC83B  -- vehicle, flag
local SET_VEHICLE_FIXED                = 0x562E51A9867EED7D  -- vehicle
local SET_VEHICLE_STRONG               = 0x36077FC254CEAAEA  -- vehicle, flag
local HAS_ENTITY_COLLIDED_WITH_ANYTHING = 0x38B06F0020E78AE1 -- entity -> flag
local GET_VEHICLE_BODY_HEALTH          = 0x81CC3E91BDEEC47A  -- vehicle -> health
local SET_DISABLE_VEHICLE_PETROL_TANK_DAMAGE = 0x5DFFE3EBA86A0418 -- vehicle, flag
local SET_DISABLE_VEHICLE_PETROL_TANK_FIRES  = 0xE64FB50048F67954 -- vehicle, flag
local SET_VEHICLE_PETROL_TANK_HEALTH   = 0x1C4136B3954D6E71  -- vehicle, health
local SET_VEHICLE_ENGINE_HEALTH        = 0x74B9AB107423A466  -- vehicle, health
local SET_PED_DENSITY_MULTIPLIER_THIS_FRAME          = 0x20E10293D13ADD21 -- multiplier
local SET_SCENARIO_PED_DENSITY_MULTIPLIER_THIS_FRAME = 0x5E3FC76785AA9EBC -- multiplier
local SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME      = 0x03D84ECC9F9C8B14 -- multiplier
local SET_RANDOM_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME = 0x6F1E15F3E06E2BBB -- multiplier
local SET_PARKED_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME = 0xC729E2B501205689 -- multiplier
local SET_AMBIENT_PED_DENSITY_MULTIPLIER_THIS_FRAME  = 0x1DF591DA54F2AAC0 -- multiplier
local DISABLE_AMBIENT_ROAD_POPULATION  = 0x577DA37A39233D5C  -- flag, flag
local ENABLE_AMBIENT_ROAD_POPULATION   = 0x1ADD715E436F420B
local FREEZE_ENTITY_POSITION           = 0x294E68AB82610485  -- entity, flag
local SET_RANDOM_TRAINS                = 0x817D5675EEA93911  -- flag
local SET_RANDOM_BOATS                 = 0xB1C924780BB2BB92  -- flag
local SET_CREATE_RANDOM_COPS           = 0xFDB2AC92EFD1974D  -- flag

local MISSION_GOTO = 4       -- the vehicle mission "go to these coordinates"
local ACTION_BRAKE = 1       -- the temporary action "brake"
local ARRIVED = 25           -- metres from the destination at which the drive ends
-- The benchmark's circuit is one line (circuit.txt: the way the title's own driver takes round the loop, a point
-- every 5 m at most), and the title's driver is led along it: it is aimed at the point of the line LINE_AHEAD
-- metres ahead of the vehicle, and at a further one once LINE_AGAIN metres are left to it. So the place aimed at
-- is never near: the driver neither leaves the road for it nor slows to reach it (aimed at one checkpoint
-- after the other it did both, and took detours after a missed one). It takes its own way to that place, which
-- is why the line is made of the way it takes (benchmark_record).
--   Speed: the driving style's, lowered before a bend of the line to the bend's own (`g` m/s2 sideways on the
--   circle through the points 8 m before and after, CORNER_SLOWEST at least), from far enough to slow down
--   to it at CORNER_BRAKE: the title's driver takes a bend at the cruise speed it was given. And TURN_FASTEST
--   at most wherever the line changes direction, a wide fork too: that is the speed the line was driven at when
--   it was recorded; at 25 m/s the title's driver stopped at a fork of 28 degrees and went round the block.
--   The next place is given where the line is straight (LINE_LEAST metres left at the latest): given in a
--   turn, the title's driver starts its way again from there, and has been seen to swerve.
local LINE_AHEAD = 320
local LINE_AGAIN = 160
local LINE_LEAST = 80
local TURN_FASTEST = 16
local LINE_AWAY = 15         -- metres from the line beyond which the vehicle is not on it
-- A vehicle still twice running at one place (SKIP_NEAR metres, |dx| + |dy|) on the circuit: asked again for the same place, the
-- title's driver queues behind the same vehicle or light (seen at 27 fps on a 4070, never leaving 1.2 km). The
-- place aimed at is moved SKIP_METRES further along the line, and the benchmark's report counts it. Nothing is
-- added to the lap: how far along it the vehicle is stays where the vehicle is.
local SKIP_AFTER = 2
local SKIP_NEAR = 30
local SKIP_METRES = 75
local CORNER_SLOWEST = 8
local CORNER_BRAKE = 5
local POLL = 0.5             -- seconds between two looks at the title

-- Driving styles: the title's own style flags (what the driver stops for, avoids and obeys), the cruise
-- speed in metres a second, and the driver's ability and aggressiveness. Aggressive goes faster and passes:
-- as Normal it stops for cars and peds (1 + 2) and changes lanes around what blocks it (524288), and it also
-- swerves around cars, stopped cars, peds and objects (4 + 8 + 16 + 32), does not stop at lights, and keeps to its side of the road.
local STYLES = {
  -- All stop for cars and people (1 + 2), steer round stopped cars, people and objects
  -- (8 + 16 + 32) and change lanes round what blocks them (524288), with no short cut off the road (262144 left
  -- out). Cautious and Normal stop at lights (128); Normal and Aggressive also swerve round moving cars (4).
  { name = "Cautious",   flags = 524475, speed = 13, ability = 1.0, aggressiveness = 0.0, wrong_way = 0, g = 3.5 },
  { name = "Normal",     flags = 524479, speed = 19, ability = 1.0, aggressiveness = 0.2, wrong_way = 0, g = 6 },
  { name = "Aggressive", flags = 524351, speed = 27, ability = 1.0, aggressiveness = 0.6, wrong_way = 0, g = 8 },
}
-- Straight-line distance of the drive to a place: the road is followed until 5 m from it (with 20 the driver
-- left the road 20 m before the place and cut the corners into walls; -1 took detours).
local STRAIGHT = 5
-- Seconds the benchmark waits at the wheel, at its start, before it drives: none, as it starts once the
-- intro scene is over (see unattended). It still waits for the searches of the title's memory (see bench_ready).
local START_WAIT = 0

-- The vehicles to spawn: models seen to spawn in the title (1.0.2.1). Only these: asking the title's spawn
-- for a model it does not have ends the title.
local VEHICLES = {
  { key = "sultan",    name = "Sultan (car)",       command = "spawn sultan" },
  { key = "buffalo",   name = "Buffalo (car)",      command = "spawn buffalo" },
  { key = "dominator", name = "Dominator (car)",    command = "spawn dominator" },
  { key = "sanchez",   name = "Sanchez (dirt bike)", command = "spawn sanchez" },
}

-- config.txt: `name = value` lines, `#` for comments. What is not there keeps the value here.
local config = {
  show_hud = false,            -- draw the indicator at the top of the picture (off: the F4 page only)
  key = "none",                -- a key that turns it on and off (F9, K, Num5: the names of leonida.key_down)
  skip_menus = false,          -- press Enter every 10 s until the player is in the world
  spawn_vehicle = false,       -- at the start: spawn `vehicle` on the nearest road, the player at its wheel, engine on
  vehicle = "sultan",          -- sultan | buffalo | dominator | sanchez
  start_on = false,            -- the autopilot on by itself once the player is in the world
  destination = "roam",        -- roam | waypoint | saved | the name of a place of places.txt
  style = "normal",            -- cautious | normal | aggressive
  autopilot_benchmark = false, -- at the start: the benchmark (laps of circuit.txt)
  benchmark_laps = 1,          -- how many laps the benchmark drives
  benchmark_exit = false,      -- end the title once the benchmark's report is written
  benchmark_fixed_day = false, -- hold noon and am_sunny during the benchmark
  -- While the benchmark runs (each can be turned off here or on the page):
  no_damages = true,           -- the vehicle and the player take no damage (no dents, no burst tyres)
  infinite_fuel = true,        -- the tank is kept full (the title has no native for its fuel: what is left is
                               -- written in its memory), cannot leak, and the engine stays whole
  no_npc = true,               -- no traffic and no people (the traffic off, the people cleared, the scripts'
                               -- vehicles and those in service set aside)
  benchmark_record = false,    -- write the way driven to line-driven.txt when the benchmark ends (to make a
                               -- circuit.txt of it)
}
-- The page's destination, style and speed are kept for the next runs (a Mandy without `leonida.keep`: this run only);
-- config.txt goes before them. Not the autopilot itself: a vehicle does not set off alone in the next run.
local kept = leonida.kept or function() end
local keep = leonida.keep or function() end
local function keep_key(key) return (key:gsub("%s", "_")) end
config.destination = kept("destination") or config.destination
config.style = kept("style") or config.style
local kept_speed = tonumber(kept("speed"))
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
      if name == "style" then kept_speed = nil end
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
  if what == "start" and x and y and z then
    circuit.start = { x, y, z, tonumber(heading), clear = 15 }
  elseif what == "point" and x and y and z then
    circuit.points[#circuit.points + 1] = { x, y, z }
  end
end

-- start.txt (written by "Set the benchmark start here"): the place and heading the benchmark starts from,
-- in place of the circuit's own.
do
  local x, y, z, heading = (leonida.read_file("start.txt") or ""):match("(-?[%d.]+)%s+(-?[%d.]+)%s+(-?[%d.]+)%s+(-?[%d.]+)")
  if tonumber(x) and tonumber(y) and tonumber(z) and tonumber(heading) then
    circuit.start = { tonumber(x), tonumber(y), tonumber(z), tonumber(heading), clear = 15 }
  end
end
-- The line's own figures: each point's distance from the first along the line, the lap's length, and the
-- speed of the bend at each point.
local function line_gap(i, j)
  if circuit.length <= 0 then return 0 end
  return (circuit.at[j] - circuit.at[i]) % circuit.length
end
-- The first point `metres` further along the line than point i (back along it with `back`).
local function line_walk(i, metres, back)
  local p, n, run = circuit.points, #circuit.points, 0
  while run < metres do
    local j = back and (i - 2) % n + 1 or i % n + 1
    run = run + math.sqrt((p[j][1] - p[i][1]) ^ 2 + (p[j][2] - p[i][2]) ^ 2)
    i = j
    if run == 0 then break end
  end
  return i
end
do
  local p, n, run = circuit.points, #circuit.points, 0
  circuit.at, circuit.radius, circuit.turns = {}, {}, {}
  for i = 1, n do
    local q = p[i % n + 1]
    circuit.at[i] = run
    run = run + math.sqrt((q[1] - p[i][1]) ^ 2 + (q[2] - p[i][2]) ^ 2)
  end
  circuit.length = run
  for i = 1, n do
    local a, b, c = p[line_walk(i, 8, true)], p[i], p[line_walk(i, 8)]
    local ab = math.sqrt((b[1] - a[1]) ^ 2 + (b[2] - a[2]) ^ 2)
    local bc = math.sqrt((c[1] - b[1]) ^ 2 + (c[2] - b[2]) ^ 2)
    local ac = math.sqrt((c[1] - a[1]) ^ 2 + (c[2] - a[2]) ^ 2)
    local cross = math.abs((b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]))
    circuit.radius[i] = cross > 1e-6 and ab * bc * ac / (2 * cross) or math.huge
    -- A bend only where the line turns: by 15 degrees at least between 20 m before and 20 m after. A step
    -- sideways (the line moves over where the lanes change) is no bend, and is not slowed down for.
    local far_a, far_c = p[line_walk(i, 20, true)], p[line_walk(i, 20)]
    local ux, uy, wx, wy = b[1] - far_a[1], b[2] - far_a[2], far_c[1] - b[1], far_c[2] - b[2]
    local turn = math.abs(math.atan(ux * wy - uy * wx, ux * wx + uy * wy))
    if turn < math.rad(15) then circuit.radius[i] = math.huge end
    -- A change of direction, a wide one too (a fork): 15 degrees at least between 40 m before and 40 m after.
    far_a, far_c = p[line_walk(i, 40, true)], p[line_walk(i, 40)]
    ux, uy, wx, wy = b[1] - far_a[1], b[2] - far_a[2], far_c[1] - b[1], far_c[2] - b[2]
    turn = math.abs(math.atan(ux * wy - uy * wx, ux * wx + uy * wy))
    circuit.turns[i] = turn >= math.rad(15) or circuit.radius[i] < math.huge
  end
end
-- Whether the line is straight around point i: no change of direction from 20 m before it to 60 m after.
local function line_straight(i)
  local n, run = #circuit.points, 0
  i = line_walk(i, 20, true)
  while run <= 80 do
    if circuit.turns[i] then return false end
    local j = i % n + 1
    local step = line_gap(i, j)
    if step <= 0 then break end
    run, i = run + step, j
  end
  return true
end
-- The speed at point i for a driving style: its own, lowered so that each bend within reach is come to at the
-- bend's speed (10 m early: the speed is set with a little delay).
local function line_speed(i, style)
  local top, want, n, run = style.speed, style.speed, #circuit.points, 0
  while run < 150 do
    local v = math.max(CORNER_SLOWEST, math.sqrt(style.g * circuit.radius[i]))
    if circuit.turns[i] then v = math.min(v, TURN_FASTEST) end
    if v < top then want = math.min(want, math.sqrt(v * v + 2 * CORNER_BRAKE * math.max(0, run - 10))) end
    local j = i % n + 1
    local step = line_gap(i, j)
    if step <= 0 then break end
    run, i = run + step, j
  end
  return want
end
local bench = nil            -- the benchmark under way: { stage, i, t, off, to, speed, lap, laps = {}, ms = {}, last }
-- Where a place is on the line: the segment nearest to it, from the one found last to `reach` metres further
-- (never back, and never on another street of the loop). Sets bench.i (the segment's first point), bench.t
-- (how far along it, 0 to 1) and bench.off (metres from the line); true when the line's end was passed.
local function line_find(x, y, reach)
  local p, n = circuit.points, #circuit.points
  -- (The reach is counted from where the vehicle was on the line, not from the point before it: on a line of far
  -- apart points the next stretch would never be looked at.)
  local best, best_d, best_t, j = bench.i, nil, 0, bench.i
  local run = -(bench.t or 0) * line_gap(bench.i, bench.i % n + 1)
  while run <= reach do
    local k = j % n + 1
    local vx, vy = p[k][1] - p[j][1], p[k][2] - p[j][2]
    local len2 = vx * vx + vy * vy
    if len2 <= 0 then break end
    local t = math.max(0, math.min(1, ((x - p[j][1]) * vx + (y - p[j][2]) * vy) / len2))
    local d = (p[j][1] + t * vx - x) ^ 2 + (p[j][2] + t * vy - y) ^ 2
    if not best_d or d < best_d then best, best_d, best_t = j, d, t end
    run, j = run + math.sqrt(len2), k
  end
  local lapped = best < bench.i
  bench.i, bench.t, bench.off = best, best_t, math.sqrt(best_d or 0)
  return lapped
end
-- How far along the line the vehicle is, in metres from its first point.
local function line_along()
  local n = #circuit.points
  return circuit.at[bench.i] + (bench.t or 0) * line_gap(bench.i, bench.i % n + 1)
end

-- start-request.txt, not empty: the start is taken from where the player is when the mod loads.
local want_start = ((leonida.read_file("start-request.txt") or ""):match("%S")) ~= nil

local on, style, destination = false, 2, 1
for i, s in ipairs(STYLES) do
  if s.name:lower() == config.style then style = i end
end
if kept_speed then STYLES[style].speed = math.max(20, math.min(250, kept_speed)) / 3.6 end
for i, d in ipairs(DESTINATIONS) do
  if d.key == config.destination or keep_key(d.key) == config.destination then destination = i end
end
local me, vehicle, waypoint = nil, nil, nil
local driving = nil          -- what the task given last was for: { vehicle, mode, x, y }
local note, note_until = nil, 0
local asked, polled = {}, -10
local scene = {}             -- the title's intro scene: { seen, ok_since, asked }

local function say(...) leonida.log("AUTOPILOT", ...) end
local function tell(text, seconds)
  note, note_until = text, leonida.time() + (seconds or 4)
  say(text)
end

-- What each batch asked for was for, by its ticket.
local function natives(what, list)
  local ticket, why = leonida.natives(list)
  if ticket then
    asked[ticket] = what
  elseif not note then
    tell("Not available: " .. tostring(why), 8)
  end
  return ticket
end

local function f(x) return leonida.f32_bits(x) end

-- The driver's settings.
local function tune(list)
  local s = STYLES[style]
  list[#list + 1] = { SET_DRIVER_ABILITY, me[1], me[2], f(s.ability) }
  list[#list + 1] = { SET_DRIVER_AGGRESSIVENESS, me[1], me[2], f(s.aggressiveness) }
  return s
end

-- The benchmark's options on its vehicle and player (value true), or back as the title had them (false).
local function bench_options(veh, ped, value, opts)
  local list, yes, no = {}, value and 1 or 0, value and 0 or 1
  if opts.no_damages then
    list[#list + 1] = { SET_ENTITY_INVINCIBLE, veh[1], veh[2], yes }
    list[#list + 1] = { SET_ENTITY_CAN_BE_DAMAGED, veh[1], veh[2], no }
    list[#list + 1] = { SET_VEHICLE_CAN_BE_VISIBLY_DAMAGED, veh[1], veh[2], no }
    list[#list + 1] = { SET_VEHICLE_TYRES_CAN_BURST, veh[1], veh[2], no }
    list[#list + 1] = { SET_VEHICLE_WHEELS_CAN_BREAK, veh[1], veh[2], no }
    list[#list + 1] = { SET_VEHICLE_STRONG, veh[1], veh[2], yes }
    if ped then list[#list + 1] = { SET_ENTITY_INVINCIBLE, ped[1], ped[2], yes } end
    if value then list[#list + 1] = { SET_VEHICLE_FIXED, veh[1], veh[2] } end
  end
  if opts.infinite_fuel then
    list[#list + 1] = { SET_DISABLE_VEHICLE_PETROL_TANK_DAMAGE, veh[1], veh[2], yes }
    list[#list + 1] = { SET_DISABLE_VEHICLE_PETROL_TANK_FIRES, veh[1], veh[2], yes }
  end
  if #list > 0 then natives(value and "protect" or "unprotect", list) end
end

-- The fuel itself. The title has no native for it: what is left is kept in a part of the vehicle, found in the
-- title's memory. That part holds [+0x08] the vehicle it belongs to, [+0xc8] the address of its own +0xd0,
-- [+0xd0] the tank's capacity and [+0xd4] what is left in it, both floats in litres (50 for a saloon, which
-- comes about half full and burns some 2 l a lap). Nothing in the vehicle points to that part, so the title's
-- memory is searched for the vehicle's address, 256 MB a look (what one scan may cover), outward from the
-- vehicle; then every look fills the tank. The vehicle's address is in a global of the title, found by its code:
-- the pattern Mandy itself finds it with (game_actions.rs, "the function that records the vehicle the player
-- is in").
local MEMORY = {
  vehicle = "56 57 48 83 EC 38 48 89 CE 48 8D 0D ?? ?? ?? ?? 48 89 F2 E8 ?? ?? ?? ?? 48 85 F6 0F 84 ?? ?? ?? ?? "
    .. "48 89 F1 E8 ?? ?? ?? ?? 84 C0 0F 85",
  piece = 0x10000000, pieces = 48,   -- 6 GB each side of the vehicle
  retry = 30, tries = 3,             -- a search that found nothing is done again 30 s later, 3 in all
}
local tank = {}

-- Where the title keeps the player's vehicle (its record: see the sweep), or nil when the title's memory is
-- not to be had.
local function memory_vehicle()
  local mem = leonida.memory
  if not (mem and mem.scan and mem.base and mem.read_bytes and mem.write_bytes and mem.read_u64 and mem.read_i32) then
    return
  end
  if MEMORY.global == nil then
    MEMORY.global = false
    -- One place of the title's code only, and a global inside the title's image: anything else is not it.
    local base, size = mem.base()
    local hits = mem.scan(MEMORY.vehicle, { max = 2 })
    local rel = hits and #hits == 1 and mem.read_i32(hits[1] + 12)
    local global = rel and hits[1] + 16 + rel
    if global and base and global > base and global < base + size then
      MEMORY.global = global
    else
      say("Benchmark: the player's vehicle is not found in the title's memory (another version of the title?): "
        .. "its fuel and the vehicles in service are left to the title")
    end
  end
  local veh = MEMORY.global and mem.read_u64(MEMORY.global)
  if veh and veh >= 0x10000 and veh < 0x7FFFFFFFFFFF then return veh end
end

-- The bytes of 64-bit values as a scan's pattern.
local function memory_pattern(...)
  return (string.pack(string.rep("<i8", select("#", ...)), ...):gsub(".", function(c)
    return string.format("%02X ", c:byte())
  end))
end

-- One look's piece of a search for `pattern` around `near` (state.step counts them): the piece `near` is in,
-- then one above, one below, two above... Its hits, or nil once every piece was searched: the search then
-- starts again MEMORY.retry seconds later, MEMORY.tries times in all.
local function memory_search(state, near, pattern)
  local now = leonida.time()
  if (state.tries or 0) >= MEMORY.tries or (state.wait and now < state.wait) then return nil end
  local k = state.step or 0
  if k >= MEMORY.pieces then
    state.step, state.tries, state.wait = 0, (state.tries or 0) + 1, now + MEMORY.retry
    return nil, state.tries >= MEMORY.tries
  end
  state.step = k + 1
  local start = (near // MEMORY.piece + ((k % 2 == 1) and (k + 1) // 2 or -(k // 2))) * MEMORY.piece
  if start < 0x10000 then return {} end
  -- A scan takes 0.1 to 0.2 s of the frame it is in: that frame is not counted in the lap's (see the samples).
  if bench then bench.skip = 2 end
  return leonida.memory.scan(pattern, { start = start, size = MEMORY.piece, max = 10000 }) or {}
end

-- `n` bytes at `at`. When some of them cannot be read (the end of what the title has there), what can be is
-- read a page at a time, the rest as zeros; nil when nothing can.
local function memory_block(at, n)
  local mem = leonida.memory
  local blob = mem.read_bytes(at, n)
  if blob then return blob end
  local parts, any, o = {}, false, 0
  while o < n do
    local len = math.min(n - o, 0x1000 - (at + o) % 0x1000)
    local part = mem.read_bytes(at + o, len)
    any = any or part ~= nil
    parts[#parts + 1] = part or string.rep("\0", len)
    o = o + len
  end
  return any and table.concat(parts) or nil
end

-- The tank's capacity and what is left in it when `at` is the tank of the vehicle at `veh`.
local function tank_check(at, veh)
  local mem = leonida.memory
  local base, size = mem.base()
  local vt = base and mem.read_u64(at)
  -- An object of the title's (its vtable is in the title's image) that belongs to the vehicle and points to
  -- its own +0xd0.
  if not vt or vt <= base or vt >= base + size then return end
  if mem.read_u64(at + 0x08) ~= veh or mem.read_u64(at + 0xc8) ~= at + 0xd0 then return end
  local raw = mem.read_bytes(at + 0xd0, 8)
  if not raw then return end
  local cap, left = string.unpack("<ff", raw)
  if cap == cap and left == left and cap >= 5 and cap <= 2000 and left >= 0 and left <= cap + 1 then
    return cap, left
  end
end

-- Every look while the benchmark has its vehicle (infinite_fuel): the tank found, then kept full.
local function bench_fuel()
  if not (bench and bench.protected and bench.protected.infinite_fuel) then return end
  local veh = memory_vehicle()
  if not veh then return end
  if tank.veh ~= veh then tank = { veh = veh } end
  if tank.at then
    local cap, left = tank_check(tank.at, veh)
    if cap then
      if left < cap then leonida.memory.write_bytes(tank.at + 0xd4, string.pack("<f", cap)) end
      return
    end
    tank = { veh = veh }   -- the title moved it: searched again
  end
  local hits, over = memory_search(tank, veh, memory_pattern(veh))
  for _, hit in ipairs(hits or {}) do
    local cap, left = tank_check(hit - 8, veh)
    if cap then
      tank.at = hit - 8
      leonida.memory.write_bytes(tank.at + 0xd4, string.pack("<f", cap))
      say(string.format("Benchmark fuel: a %.0f l tank, %.0f%% full: filled, and kept full", cap, 100 * left / cap))
      return
    end
  end
  if over then say("Benchmark fuel: the tank was not found, the fuel is left to the title") end
end

-- Every look while the benchmark drives: the tank kept full, and the tank and the engine kept whole (their
-- health is 0 to 1 in this title).
local function bench_refuel(veh)
  if not (bench.protected and bench.protected.infinite_fuel) then return end
  bench_fuel()
  natives("refuel", {
    { SET_VEHICLE_PETROL_TANK_HEALTH, veh[1], veh[2], f(1.0) },
    { SET_VEHICLE_ENGINE_HEALTH, veh[1], veh[2], f(1.0) },
  })
end

-- Every look while the benchmark drives (no_damages): whether the vehicle hit something and its body's health
-- are asked, and it is fixed at once when it did or when that health went down (see answers): a hit can still
-- mark a vehicle that takes no damage.
local function bench_watch(veh)
  if not (bench.protected and bench.protected.no_damages) then return end
  natives("hits", {
    { HAS_ENTITY_COLLIDED_WITH_ANYTHING, veh[1], veh[2] },
    { GET_VEHICLE_BODY_HEALTH, veh[1], veh[2] },
  })
end

-- Every frame while the benchmark runs (no_npc): the people. The title has no command known that stops it
-- making them: its densities at 0 lower their number only in part (its own scripts set theirs every frame
-- too), so what it has made within 150 m of the player (where it makes them: 300 m clears no more) is cleared
-- every frame as well; the player's own vehicle is kept. Counted with the title's ped pool: about 240 peds
-- around the player without this, 10 to 30 with it; cleared every 2 s, 100 are back in between. A clear of
-- 500 m ended the title, and so did DISABLE_AMBIENT_ROAD_POPULATION(1, 1).
local NPC_CLEAR = 150
local function bench_no_npc()
  if not bench.no_npc then return end
  local zero = leonida.f32_bits(0)
  local list = {
    { SET_PED_DENSITY_MULTIPLIER_THIS_FRAME, zero },
    { SET_SCENARIO_PED_DENSITY_MULTIPLIER_THIS_FRAME, zero },
    { SET_AMBIENT_PED_DENSITY_MULTIPLIER_THIS_FRAME, zero },
    { SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME, zero },
    { SET_RANDOM_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME, zero },
    { SET_PARKED_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME, zero },
  }
  -- Only once the player drives: before, the clear takes the spawned vehicle the player is not in yet
  -- (seen in the title: "no vehicle").
  local x, y, z = leonida.player_position()
  if x and vehicle and bench and bench.stage == "laps" then
    local v0, v1 = leonida.vector_slots(x, y, z)
    list[#list + 1] = { CLEAR_AREA, v0, v1, f(NPC_CLEAR), CLEAR_FLAG }
  end
  leonida.natives(list)
end

-- While the benchmark drives (no_npc): the vehicles the title's scripts make (buses, lorries, motorbikes,
-- patrol cars and parked ones; mission entities, each of a script of its own) and those in service on their
-- line. The clear above leaves them, on purpose, and no density stops them. Each is set under the road below
-- the player and frozen there: out of the way and of the picture, for the rest of the game. It is not deleted:
-- DELETE_ENTITY on it ended the title (as did SET_ENTITY_AS_MISSION_ENTITY before it, a search over 150 m,
-- CREATE_ITEMSET and, after a minute, shape tests along the line). They are not asked of the title either: its
-- search for the closest vehicle of any model (0xC9BAE7E4AD0BA2FC with model 0) ends the title now and then, in
-- its look at the seats of the vehicles around (seen at its image's +0x4bebb60), and gives no bus on its line
-- whatever the flags; nor does its other search (0x9BF5426069120B2A, a random vehicle in a sphere). A clear
-- with every category (0xFFFFFFFF) leaves them too, and the unnamed clear 0x13EF4B1E67AE2185 (place, radius,
-- three flags) ended nothing and removed none of them over three laps. They are found in the title's memory
-- instead (see bench_sweep_memory).
-- What was found there is set under the road below the player and frozen, the player's own left alone.
-- A vehicle that is back near the player (the title's script put it back, or it never moved) is set aside
-- again, AWAY_MOST times in all: then it is left where it is, so one that cannot be moved costs no more.
local AWAY_MOST = 3
local function bench_away(found)
  local x, y = leonida.player_position()
  if not (bench and bench.no_npc and bench.stage == "laps" and vehicle and x) then return end
  local v0, v1 = leonida.vector_slots(x, y, -150)
  local list, done = {}, {}
  bench.aside = bench.aside or {}
  for _, e in ipairs(found) do
    local mine = (e[1] == vehicle[1] and e[2] == vehicle[2])
      or (bench.protected and e[1] == bench.protected[1] and e[2] == bench.protected[2])
    local times = bench.aside[e[2]] or 0
    if e[1] ~= 0 and not mine and not done[e[2]] and times < AWAY_MOST then
      done[e[2]] = true
      bench.aside[e[2]] = times + 1
      list[#list + 1] = { SET_ENTITY_COORDS_NO_OFFSET, e[1], e[2], v0, v1, 0, 0, 0, 0 }
      list[#list + 1] = { FREEZE_ENTITY_POSITION, e[1], e[2], 1 }
      if times == 0 then
        bench.swept = (bench.swept or 0) + 1
        if bench.swept <= 40 then
          say(string.format("Benchmark: a vehicle of the title's scripts set out of the way (%x, %d so far)",
            e[2], bench.swept))
        end
      elseif times + 1 == AWAY_MOST then
        say(string.format("Benchmark: a vehicle of the title's scripts is back each time (%x): left where it is",
          e[2]))
      end
    end
  end
  if #list > 0 then natives("away", list) end
end
-- Every look while the benchmark drives (no_npc): those vehicles, found in the title's memory. Its vehicles
-- are records of 0x100 bytes in one pool, the player's among them at the index its id holds ([+0x9c], low 16 bits):
-- [+0x00] a vtable, [+0x70] the place in a cell of 32 m (three floats) and [+0x7c] that cell (two 16-bit
-- numbers, x and y). An entity a script was given has an id object of 0x20 bytes, all of them in one pool too:
-- a vtable, the two words a native takes and returns for it, and its record. So the id objects are found
-- (searched for the player's vehicle's own, as the tank is), and every vehicle with one within SWEEP_FAR
-- metres of the player is set aside as above, SWEEP_MOST a look, the nearest first. One lap of the circuit sets
-- some 20 to 40 aside; one or two come back and are left (see AWAY_MOST). The vehicles without an id are the
-- title's own traffic, which the clear removes, and its parked ones.
local SWEEP_FAR, SWEEP_MOST = 150, 12
local ids = {}
local function record_place(blob, o)
  local x, y, z = string.unpack("<fff", blob, o + 0x71)
  local cx, cy = string.unpack("<i2i2", blob, o + 0x7d)
  return cx * 32 + x, cy * 32 + y, z
end
local function bench_sweep_memory()
  if not (bench.no_npc and vehicle) then return end
  local rec = memory_vehicle()
  if not rec then return end
  local mem = leonida.memory
  local base, size = mem.base()
  if not base then return end
  if ids.rec ~= rec or ids.word ~= vehicle[2] then ids = { rec = rec, word = vehicle[2] } end
  if not ids.at then
    local hits, over = memory_search(ids, rec, memory_pattern(vehicle[1], vehicle[2], rec))
    for _, hit in ipairs(hits or {}) do
      local vt = mem.read_u64(hit - 8)
      if vt and vt > base and vt < base + size then
        ids.at, ids.vt = hit - 8, vt
        break
      end
    end
    if over then say("Benchmark: the vehicles in service were not found in the title's memory, they are left") end
    if not ids.at then return end
  end
  local mine, px, py = mem.read_bytes(rec, 0x100), leonida.player_position()
  if not (mine and px) then return end
  local mx, my, mz = record_place(mine, 0)
  -- The records near the player, the player's own left out, and those already under the road. A record is
  -- one of the pool's when its id holds its own index: what lies after the pool is not taken for a vehicle.
  local pool = rec - (string.unpack("<I4", mine, 0x9d) & 0xFFFF) * 0x100
  local near = {}
  for c = 0, 7 do
    local blob = memory_block(pool + c * 0x10000, 0x10000)
    for o = 0, blob and 0xFF00 or -1, 0x100 do
      local vt, at = string.unpack("<i8", blob, o + 1), pool + c * 0x10000 + o
      local index = string.unpack("<I4", blob, o + 0x9d) & 0xFFFF
      if vt > base and vt < base + size and at ~= rec and index == c * 0x100 + o // 0x100 then
        local x, y, z = record_place(blob, o)
        local d = math.sqrt((x - mx) ^ 2 + (y - my) ^ 2 + (z - mz) ^ 2)
        if d < SWEEP_FAR and z > -100 then near[#near + 1] = { d = d, at = at } end
      end
    end
  end
  if #near == 0 then return end
  table.sort(near, function(a, b) return a.d < b.d end)
  -- Their ids: the pool of id objects is read around the player's vehicle's (2048 each side, where there are).
  local word = {}
  for c = -8, 7 do
    local blob = memory_block(ids.at + c * 0x2000, 0x2000)
    for o = 0, blob and 0x1FE0 or -1, 0x20 do
      local vt, w1, w2, of = string.unpack("<i8i8i8i8", blob, o + 1)
      if vt == ids.vt and w1 == vehicle[1] then word[of] = w2 end
    end
  end
  local found = {}
  for _, v in ipairs(near) do
    local w2 = word[v.at]
    if w2 and #found < SWEEP_MOST and ((bench.aside or {})[w2] or 0) < AWAY_MOST then
      found[#found + 1] = { vehicle[1], w2 }
    end
  end
  return found
end

-- The title's traffic on the roads, its trains, boats and patrol cars: off for the benchmark (no_npc), back after.
local function bench_population(off)
  local on = off and 0 or 1
  local list = off and { { DISABLE_AMBIENT_ROAD_POPULATION, 1, 0 } } or { { ENABLE_AMBIENT_ROAD_POPULATION } }
  list[#list + 1] = { SET_RANDOM_TRAINS, on }
  list[#list + 1] = { SET_RANDOM_BOATS, on }
  list[#list + 1] = { SET_CREATE_RANDOM_COPS, on }
  natives(off and "population off" or "population on", list)
end

-- Where the autopilot drives to now and what for; nil for free roam or when there is nowhere to go yet.
local function target()
  if bench then
    if bench.stage == "laps" and bench.to then return circuit.points[bench.to], "circuit" end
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
    -- On the circuit the place is far ahead on the line and the speed is the line's (see bench_think); the
    -- driver does not wait at the lights there (128: the lap would last as long as they do) and takes no
    -- short cut off the road (262144).
    local speed = mode == "circuit" and bench and bench.speed or s.speed
    local flags = mode == "circuit" and (s.flags & ~(128 | 262144)) or s.flags
    list[#list + 1] = { TASK_VEHICLE_MISSION_COORS_TARGET, me[1], me[2], vehicle[1], vehicle[2], v0, v1,
                        MISSION_GOTO, f(speed), flags, f(ARRIVED * 0.5), f(STRAIGHT), s.wrong_way }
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
    spawn = { stage = "spawn", at = now, tries = 40, road = road }
  else
    spawn = { stage = "road", at = now, tries = 40 }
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

local take_spawned

local function spawn_step(now)
  if not spawn or now < spawn.at or spawn.asked then return end
  local x, y, z = leonida.player_position()
  if not (me and x) then
    spawn.at = now + 1
    return
  end
  local v0, v1 = leonida.vector_slots(x, y, z)
  if spawn.stage == "spawn" then
    spawn_now()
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
      { GET_CLOSEST_VEHICLE_NODE_WITH_HEADING, v0, v1, place, heading, 1, f(3), 0 },
      { GET_CLOSEST_VEHICLE_NODE_WITH_HEADING, v0, v1, leonida.native_scratch(8), leonida.native_scratch(12), 0, f(3), 0 },
      { GET_POSITION_BY_SIDE_OF_ROAD, v0, v1, 0, leonida.native_scratch(16) },
    })
  elseif spawn.stage == "find" then
    -- The vehicle the title's spawn made, from the title itself: nothing until it is there (its model may
    -- have to be loaded first).
    take_spawned(leonida.spawned_vehicle())
  end
end

-- The node the title found: a vector written as three floats, either one after the other or one a slot.
local function road_found(batch)
  if not spawn then return end
  spawn.asked = nil
  local raw, from = batch.scratch, spawn.from
  local road = nil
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
  if road and not me then
    tell("No player reference yet: spawning where you stand", 6)
  elseif road then
    spawn.road = road
    local v0, v1 = leonida.vector_slots(road[1], road[2], road[3] + 1)
    natives("move", { { SET_ENTITY_COORDS_NO_OFFSET, me[1], me[2], v0, v1, 0, 0, 0, 0 } })
    say(string.format("the nearest road: %.1f %.1f %.1f, heading %s", road[1], road[2], road[3], tostring(road[4])))
  else
    tell("No road found nearby: spawning where you stand", 6)
  end
  spawn_now()
end

take_spawned = function(v1, v2)
  if not spawn then return end
  local found = v1 and v2 and { v1, v2 } or nil
  if me and found then
    say(string.format("spawn: the title's vehicle %x", found[2]))
    local list = {
      { SET_PED_INTO_VEHICLE, me[1], me[2], found[1], found[2], -1 },
      { SET_VEHICLE_ENGINE_ON, found[1], found[2], 1, 1, 0 },
    }
    local road = spawn.road
    if road then
      local v0, v1 = leonida.vector_slots(road[1], road[2], road[3] + 1)
      if road.clear then list[#list + 1] = { CLEAR_AREA, v0, v1, f(road.clear), CLEAR_FLAG } end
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
      tell("No vehicle came from the spawn", 8)
    end
  end
end

local toggle_on, choice_style, choice_destination, number_speed

-- Where the vehicle stood at the last look and since when; forgotten when the autopilot is turned on.
local still = nil

local function set_on(value, why)
  if on == value then return end
  on = value
  if toggle_on then toggle_on:set(on) end
  if on then
    polled, still = -10, nil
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
  if number_speed then number_speed:set(math.floor(STYLES[style].speed * 3.6 + 0.5)) end
  tell("Driving style: " .. STYLES[style].name)
  if bench then bench.speed = nil end   -- the line's speed for this style is set at the next look
  -- A running task takes the new style and speed as it goes.
  if on and me and driving then
    local list = {}
    local s = tune(list)
    list[#list + 1] = { SET_DRIVE_TASK_DRIVING_STYLE, me[1], me[2], bench and (s.flags & ~(128 | 262144)) or s.flags }
    list[#list + 1] = { SET_DRIVE_TASK_CRUISE_SPEED, me[1], me[2], f(s.speed) }
    natives("tune", list)
  end
end

-- The style's cruise speed, set on the F4 page in km/h (each style keeps its own); a running task takes it now.
local function set_speed(kmh)
  local s = STYLES[style]
  s.speed = math.max(20, math.min(250, kmh)) / 3.6
  if on and me and driving then
    natives("tune", { { SET_DRIVE_TASK_CRUISE_SPEED, me[1], me[2], f(s.speed) } })
  end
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
    string.format("# vehicle %s, driving style %s, a lap of %.0f m", VEHICLES[vehicle_choice].name,
      STYLES[style].name, circuit.length),
    string.format("%-8s %9s %8s %8s %8s %9s", "lap", "seconds", "frames", "avg fps", "1% low", "worst ms"),
  }
  for i, s in ipairs(bench.laps) do
    out[#out + 1] = string.format("%-8d %9.1f %8d %8.1f %8.1f %9.1f", i, s.seconds, s.frames, s.avg_fps, s.low1_fps, s.worst_ms)
  end
  if not done then out[#out + 1] = "# stopped before the last lap" end
  local each = {}
  for i, s in ipairs(bench.laps) do each[i] = tostring(s.skips or 0) end
  out[#out + 1] = string.format("# skips: %d (by lap: %s; the place aimed at moved %d m ahead after %d stills at one place; no distance added)",
    bench.skips or 0, #each > 0 and table.concat(each, " ") or "no lap ended", SKIP_METRES, SKIP_AFTER)
  local text = table.concat(out, "\n") .. "\n"
  leonida.write_file("benchmark-report.txt", text)
  leonida.write_file(string.format("benchmark-report-%d.txt", os.time()), text)
end

local function bench_record()
  if not (bench and bench.rec and #bench.rec > 1) then return end
  local out = {}
  for i, p in ipairs(bench.rec) do out[i] = string.format("point %.1f %.1f %.1f", p[1], p[2], p[3]) end
  leonida.write_file("line-driven.txt", table.concat(out, "\n") .. "\n")
  say(string.format("Benchmark: the way driven (%d places) is in line-driven.txt", #bench.rec))
end

local function bench_stop(why, done)
  if not bench then return end
  bench_record()
  if #bench.laps > 0 or (bench.skips or 0) > 0 then bench_report(done) end
  if bench.protected then bench_options(bench.protected, me, false, bench.protected) end
  if bench.no_npc then bench_population(false) end
  if bench.fixed_day then
    leonida.game("pause 0")
    leonida.game("weather free")
  end
  bench = nil
  if on then set_on(false, why) else tell(why) end
  if done and config.benchmark_exit then leonida.exit(3) end
end

local function bench_start()
  if bench then return end
  if not circuit.start or #circuit.points < 3 then
    return tell("No circuit: circuit.txt is missing or empty", 8)
  end
  release(false)
  bench = { stage = "spawn", i = 1, t = 0, lap = 1, laps = {}, ms = {} }
  tank, ids = {}, {}   -- searched anew for each benchmark
  spawn = nil
  -- no_npc: the traffic off from now, and the start cleared over 100 m instead of 15 (what is there already).
  local start = circuit.start
  if config.no_npc then
    bench.no_npc = true
    bench_population(true)
    start = { start[1], start[2], start[3], start[4], clear = 100 }
  end
  spawn_vehicle(start)
end

-- At the start, at the wheel: the tank and the ids are searched for in the title's memory, a piece a look.
-- True once each is found, its first pass is over, or there is nothing to search (the option off, the title's
-- memory not to be had).
local function bench_ready()
  if not memory_vehicle() then return true end
  local fuel = not bench.protected.infinite_fuel or tank.at or (tank.tries or 0) > 0
  local swept = not bench.no_npc or ids.at or (ids.tries or 0) > 0
  if fuel and swept then return true end
  if not fuel then bench_fuel() end
  if not swept then bench_sweep_memory() end
  return false
end

-- Whether the vehicle stood still for STALL_SECONDS while driven: the title drops a drive task now and then
-- (its intro scene right after the world loads does), and it is then asked again.
local STALL_SECONDS = 8
local function stalled()
  local x, y = leonida.player_position()
  if not (x and driving) then
    still = nil
    return false
  end
  local now = leonida.time()
  if not still or math.abs(x - still.x) + math.abs(y - still.y) > 3 then
    still = { x = x, y = y, at = now }
    return false
  end
  if now - still.at < STALL_SECONDS then return false end
  still = { x = x, y = y, at = now }
  say(string.format("Still for %d s at %.0f %.0f: the drive is asked again", STALL_SECONDS, x, y))
  return true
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
    -- At the wheel: the benchmark's options on this vehicle, once.
    if not bench.protected then
      -- What was set is kept with it, so the end puts back the same, whatever the page says by then.
      bench.protected = { vehicle[1], vehicle[2], no_damages = config.no_damages, infinite_fuel = config.infinite_fuel }
      bench_options(bench.protected, me, true, bench.protected)
      if config.benchmark_fixed_day then
        bench.fixed_day = true
        for _, command in ipairs({ "time 12", "pause 1", "weather am_sunny" }) do
          local ok, why = leonida.game(command)
          if not ok then
            bench_stop("Benchmark stopped: " .. command .. ": " .. tostring(why))
            return "Off"
          end
        end
        -- Give the queued actions and lighting a moment before timing the laps.
        bench.go_at = leonida.time() + 2
      end
      say(string.format("Benchmark options: no_damages %s, infinite_fuel %s, no_npc %s",
        tostring(config.no_damages), tostring(config.infinite_fuel), tostring(config.no_npc)))
    end
    -- At the wheel: the title is given START_WAIT seconds to load around the start before the drive is asked.
    local now = leonida.time()
    bench.go_at = bench.go_at or now + START_WAIT
    -- The searches of the title's memory (the tank, the ids) are done here, before the lap is timed: a scan
    -- stops the title for 0.1 to 0.2 s. The drive waits for each to find its object or to end its first pass
    -- (at most MEMORY.pieces looks).
    if not bench_ready() then return "Benchmark: reading the title's memory" end
    if now < bench.go_at then return string.format("Benchmark: starting in %.0f s", bench.go_at - now) end
    bench.stage, bench.ms, bench.last = "laps", {}, nil
    local x, y, z = leonida.player_position()
    if x then
      local st = circuit.start
      say(string.format("Benchmark start: at %.1f %.1f %.1f, the start is %.1f %.1f %.1f (%.1f m apart)", x, y, z,
        st[1], st[2], st[3], math.sqrt((x - st[1]) ^ 2 + (y - st[2]) ^ 2)))
    end
    set_on(true)
    tell("Benchmark: lap 1 of " .. config.benchmark_laps)
  end
  if not vehicle then
    bench_stop("Benchmark stopped: out of the vehicle")
    return "Off"
  end
  bench_refuel(vehicle)
  bench_watch(vehicle)
  bench_away(bench_sweep_memory() or {})
  local x, y = leonida.player_position()
  local now = leonida.time()
  -- Where the vehicle is on the line.
  local lapped = x and line_find(x, y, LINE_AHEAD + 60)
  if x and config.benchmark_record then
    -- The way driven: a place every 6 m at least, written when the benchmark ends or stops.
    local rec = bench.rec or {}
    bench.rec = rec
    local last = rec[#rec]
    local _, _, z = leonida.player_position()
    if not last or (x - last[1]) ^ 2 + (y - last[2]) ^ 2 >= 36 then rec[#rec + 1] = { x, y, z or 0 } end
  end
  if x then
    if bench.seen and now > bench.seen[3] then
      bench.pace = math.sqrt((x - bench.seen[1]) ^ 2 + (y - bench.seen[2]) ^ 2) / (now - bench.seen[3])
    end
    bench.seen = { x, y, now }
  end
  if lapped then
    -- Past the line's last point: a lap.
    bench.laps[#bench.laps + 1] = stats(bench.ms)
    bench.ms = {}
    local s = bench.laps[#bench.laps]
    if s then s.skips = bench.lap_skips or 0 end
    bench.lap_skips, bench.stuck = 0, nil
    if s then
      say(string.format("Benchmark: lap %d in %.1f s, %.1f fps", bench.lap, s.seconds, s.avg_fps))
      tell(string.format("Lap %d: %.1f fps, 1%% low %.1f", bench.lap, s.avg_fps, s.low1_fps), 8)
    end
    bench.lap = bench.lap + 1
    if bench.lap > config.benchmark_laps then
      release(true)
      bench_stop("Benchmark done: benchmark-report.txt", true)
      return "Off"
    end
  end
  local speed = line_speed(bench.i, STYLES[style])
  -- Away from the line (the title's driver took another street): the bends of the line are not where the
  -- vehicle is, so the style's own speed.
  if (bench.off or 0) > LINE_AWAY then speed = STYLES[style].speed end
  do
    -- The title's driver: its speed for where the vehicle is, and a place far ahead on the line.
    local changed = not bench.speed or math.abs(speed - bench.speed) >= 1
    if changed then bench.speed = speed end
    local left = bench.to and (circuit.at[bench.to] - line_along()) % circuit.length or 0
    -- (More than half a lap left: the place is behind.)
    if not bench.to or left > circuit.length / 2 or left < LINE_LEAST
      or (left < LINE_AGAIN and line_straight(bench.i)) then
      -- (From where the vehicle is on the line, not from the point before it: on a line of far apart points
      -- that would be the place it has just reached, again and again.)
      bench.to = line_walk(bench.i, LINE_AHEAD + line_along() - circuit.at[bench.i])
      say(string.format("Benchmark: lap %d, %.0f of %.0f m, %.1f m from the line, %.1f m/s, cruise %.1f",
        bench.lap, line_along(), circuit.length, bench.off or -1, bench.pace or 0, bench.speed))
      drive()
    elseif not driving or driving.mode ~= "circuit" or driving.vehicle ~= vehicle[2] then
      drive()
    elseif stalled() then
      -- Only stills one after the other count (the one before at most two stalls ago), not one of a lap before.
      local s = bench.stuck
      if x and s and math.abs(x - s.x) + math.abs(y - s.y) <= SKIP_NEAR and now - s.at <= 2 * STALL_SECONDS + 1 then
        s.n, s.at = s.n + 1, now
      else
        s = { x = x or 0, y = y or 0, n = 1, at = now }
        bench.stuck = s
      end
      -- (Not in the first 30 m of the first lap: the title's opening scene may still hold the vehicle there.)
      if s.n >= SKIP_AFTER and (bench.lap > 1 or line_along() >= 30) then
        bench.to = line_walk(bench.to, SKIP_METRES)
        bench.skips = (bench.skips or 0) + 1
        bench.lap_skips = (bench.lap_skips or 0) + 1
        say(string.format("Benchmark: skipped %d m ahead after %d stills at %.0f %.0f", SKIP_METRES, s.n, s.x, s.y))
        bench.stuck = nil
      end
      drive()
    elseif changed and me then
      natives("tune", { { SET_DRIVE_TASK_CRUISE_SPEED, me[1], me[2], f(bench.speed) } })
    end
  end
  return string.format("Benchmark lap %d/%d, %.0f %%", bench.lap, config.benchmark_laps,
    100 * line_along() / math.max(1, circuit.length))
end

-- What the title answered to the looks, oldest first.
local function answers()
  for _, batch in ipairs(leonida.native_results()) do
    local what = asked[batch.id]
    asked[batch.id] = nil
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
    elseif what == "scene" then
      local function yes(r) return r ~= nil and (r[1] & 0xFF) ~= 0 end
      local ok = yes(batch[1]) and yes(batch[2]) and not yes(batch[3])
      local now = leonida.time()
      if ok then
        scene.ok_since = scene.ok_since or now
      else
        if not scene.seen then say("The intro scene: waiting for it to end") end
        scene.seen, scene.ok_since = true, nil
      end
    elseif what == "hits" then
      local hit = batch[1] and (batch[1][1] & 0xFF) ~= 0
      local body = batch[2] and leonida.bits_f32(batch[2][1]) or nil
      if bench and bench.protected and body and body == body then
        bench.body = bench.body or body
        local now = leonida.time()
        if (hit or body < bench.body - 0.001) and now - (bench.fixed or -10) >= 1 then
          bench.fixed = now
          bench.hits = (bench.hits or 0) + 1
          if bench.hits <= 20 then
            say(string.format("Benchmark: the vehicle hit something (body %.3f of %.3f): fixed", body, bench.body))
          end
          natives("fix", { { SET_VEHICLE_FIXED, bench.protected[1], bench.protected[2] } })
        end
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
    if not driving or driving.mode ~= "roam" or driving.vehicle ~= vehicle[2] or stalled() then drive() end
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
  if not driving or driving.mode ~= mode or driving.vehicle ~= vehicle[2] or moved or stalled() then drive() end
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
  -- Then the title's own camera, faded in: its intro scene (the camera on Jason at the house) comes a few
  -- seconds after the world and drops a drive given before it. The title has no "player controls" command
  -- known: the game's camera back is the sign. Started as soon as the scene was seen and is over, or once
  -- the game's camera showed for 15 s with no scene, or after 90 s whatever it shows.
  if now - (scene.asked or -10) >= POLL then
    scene.asked = now
    natives("scene", { { IS_GAMEPLAY_CAM_RENDERING }, { IS_SCREEN_FADED_IN }, { IS_PLAYER_SWITCH_IN_PROGRESS } })
  end
  local calm = scene.ok_since and now - scene.ok_since or 0
  if not ((scene.seen and scene.ok_since) or calm >= 15 or now - in_world >= 90) then return end
  say(string.format("In the world for %.0f s, the intro scene %s: starting", now - in_world,
    scene.seen and "seen and over" or "not seen"))
  started = true
  if config.autopilot_benchmark then
    bench_start()
  else
    if config.spawn_vehicle then spawn_vehicle() end
    if config.start_on then set_on(true) end
  end
end

-- The indicator, in the runtime's own look (the colours and the tiles of its F3 panel): a panel in the middle of
-- the top of the picture (1920 wide), a light that is green when the autopilot drives, and one tile for each
-- thing to tell; the benchmark's lap has a bar. The overlay draws rectangles and text only: a round corner is
-- made of rows, and a text's width is reckoned from its letters.
local UI = {
  ground = { 0x15, 0x12, 0x2b, 255 }, surface = { 0x1f, 0x1a, 0x3d, 255 }, track = { 0x35, 0x2d, 0x63, 255 },
  text = "#ECE9FF", muted = "#A59FCF", ok = { 0x34, 0xd3, 0x99, 255 }, off = { 0x8f, 0x89, 0xb8, 255 },
  violet = { 0x8b, 0x5c, 0xf6 }, pink = { 0xec, 0x48, 0x99 }, warn = "#FBBF24",
}
-- The rows of a corner lie over one another down to the box's middle (the colours are opaque): rows side by
-- side showed a seam between them on a picture of more than 1080 lines. A row is half a line of a 1080-line
-- picture high and set in by halves too: one pixel at 2160 lines, where whole lines made steps of two.
-- A smooth box (the panel, whose edge lies on the title's picture) has in each row of a corner, before its
-- whole pixels, the pixels the edge crosses, as opaque as the share of them the corner covers: reckoned once
-- for a radius. The tiles are not: they lie on the panel, of nearly their colour, and each pixel is a command
-- of the overlay's 1024.
local CORNERS = {}
local function corner(r)
  local rows = CORNERS[r]
  if not rows then
    rows = {}
    for half = 0, 2 * r - 1 do
      local dy, parts, inset = r - half / 2 - 0.25, {}, r
      for i = 0, 2 * r - 1 do
        local dx = r - i / 2 - 0.25
        local cover = math.max(0, math.min(1, (r - math.sqrt(dx * dx + dy * dy)) * 2 + 0.5))
        if cover >= 1 then
          inset = i / 2
          break
        elseif cover > 0.04 then
          parts[#parts + 1] = { i / 2, math.floor(255 * cover + 0.5) }
        end
      end
      rows[half] = { inset = inset, parts = parts }
    end
    CORNERS[r] = rows
  end
  return rows
end
local function round_box(x, y, w, h, r, colour, smooth)
  leonida.rect(x, y + r, w, h - 2 * r, colour)
  local last, rows = nil, smooth and corner(r)
  -- From the corner's top row down: a run goes from the first row that is set in so far down to the middle.
  for half = 0, 2 * r - 1 do
    local row = half / 2
    local inset = rows and rows[half].inset
      or math.floor(2 * (r - math.sqrt(r * r - (r - row - 0.25) ^ 2)) + 0.5) / 2
    if inset ~= last then
      leonida.rect(x + inset, y + row, w - 2 * inset, r - row + 1, colour)
      leonida.rect(x + inset, y + h - r - 1, w - 2 * inset, r - row + 1, colour)
      last = inset
    end
    for _, part in ipairs(rows and rows[half].parts or {}) do
      local faint = { colour[1], colour[2], colour[3], part[2] }
      leonida.rect(x + part[1], y + row, 0.5, 0.5, faint)
      leonida.rect(x + w - part[1] - 0.5, y + row, 0.5, 0.5, faint)
      leonida.rect(x + part[1], y + h - row - 0.5, 0.5, 0.5, faint)
      leonida.rect(x + w - part[1] - 0.5, y + h - row - 0.5, 0.5, 0.5, faint)
    end
  end
end
-- A disc with a smooth edge (the light): the overlay has no curves, so it is made of the pixels of a 2160-line
-- picture (half a line here), row by row: the whole ones in one run, and those the edge crosses each on its
-- own, as opaque as the share of them the disc covers. Reckoned once for a radius.
local DISCS = {}
local function disc(cx, cy, r, colour)
  local runs = DISCS[r]
  if not runs then
    runs = {}
    local n = 4 * r
    for j = 0, n - 1 do
      local dy, first, last = (j + 0.5) / 2 - r, nil, nil
      for i = 0, n - 1 do
        local dx = (i + 0.5) / 2 - r
        local cover = math.max(0, math.min(1, (r - math.sqrt(dx * dx + dy * dy)) * 2 + 0.5))
        if cover >= 1 then
          first, last = first or i, i
        elseif cover > 0.04 then
          runs[#runs + 1] = { i / 2 - r, j / 2 - r, 0.5, cover }
        end
      end
      if first then runs[#runs + 1] = { first / 2 - r, j / 2 - r, (last - first + 1) / 2, 1 } end
    end
    DISCS[r] = runs
  end
  for _, run in ipairs(runs) do
    leonida.rect(cx + run[1], cy + run[2], run[3], 0.5,
      { colour[1], colour[2], colour[3], math.floor(255 * run[4] + 0.5) })
  end
end
local function text_width(text, size)
  local w = 0
  for c in text:gmatch(".") do
    if c == " " then w = w + 0.28
    elseif c:match("[il.,:;|/'!]") then w = w + 0.30
    elseif c == "%" then w = w + 0.86
    elseif c:match("%d") then w = w + 0.57
    elseif c:match("[%umw]") then w = w + 0.62
    else w = w + 0.52 end
  end
  return w * size
end
local function indicator(now)
  if not config.show_hud then return end
  local busy = on or bench ~= nil
  local tiles = {}
  if bench then
    local share = bench.stage == "laps" and circuit.length > 0 and line_along() / circuit.length or nil
    tiles[1] = { string.format("%d / %d", math.min(bench.lap, config.benchmark_laps), config.benchmark_laps), "Lap" }
    tiles[2] = { share and string.format("%.0f %%", share * 100) or "Starting", "Of the lap", bar = share or 0,
      wide = 144 }
    tiles[3] = { STYLES[style].name, "Driving style" }
  elseif on then
    tiles[1] = { status, "Autopilot" }
    tiles[2] = { STYLES[style].name, "Driving style" }
  else
    tiles[1] = { config.key ~= "none" and config.key:upper() or "F4", "To turn on" }
  end
  local title, sub = "Autopilot", bench and "BENCHMARK" or (on and "ON" or "OFF")
  local head = 44 + math.max(text_width(title, 24), text_width(sub, 13)) + 18
  local wide = head + 10
  for _, t in ipairs(tiles) do
    t.w = math.max(t.wide or 0, text_width(t[1], 21), text_width(t[2], 13)) + 28
    wide = wide + t.w + 8
  end
  local left, top, high = math.floor((1920 - wide) / 2), 14, 66
  round_box(left, top, wide, high, 12, UI.ground, true)
  disc(left + 24, top + 23, 6, busy and UI.ok or UI.off)
  leonida.text(left + 44, top + 7, title, { size = 24, color = UI.text })
  leonida.text(left + 44, top + 40, sub, { size = 13, color = busy and "#34D399" or UI.muted })
  local x = left + head
  for _, t in ipairs(tiles) do
    round_box(x, top + 8, t.w, high - 16, 8, UI.surface)
    leonida.text(x + 14, top + 11, t[1], { size = 21, color = UI.text })
    if t.bar then
      -- The lap done so far: violet, pink at its end, as the runtime's own bars.
      local full = t.w - 28
      local done = math.floor(full * math.max(0, math.min(1, t.bar)) + 0.5)
      leonida.rect(x + 14, top + 42, full, 4, UI.track)
      for part = 0, 7 do
        local from, to = math.floor(done * part / 8), math.floor(done * (part + 1) / 8)
        local mix = (part + 0.5) / 8
        if to > from then
          leonida.rect(x + 14 + from, top + 42, to - from, 4, {
            math.floor(UI.violet[1] + (UI.pink[1] - UI.violet[1]) * mix),
            math.floor(UI.violet[2] + (UI.pink[2] - UI.violet[2]) * mix),
            math.floor(UI.violet[3] + (UI.pink[3] - UI.violet[3]) * mix), 255 })
        end
      end
      -- (Its label beside the figure, where "100 %" ends: it stays put while the figure grows.)
      leonida.text(x + 14 + text_width("100 %", 21) + 10, top + 19, t[2], { size = 13, color = UI.muted })
    else
      leonida.text(x + 14, top + 37, t[2], { size = 13, color = UI.muted })
    end
    x = x + t.w + 8
  end
  if note and now < note_until then
    local w = text_width(note, 18) + 44
    local nx = math.floor((1920 - w) / 2)
    round_box(nx, top + high + 8, w, 36, 10, UI.ground, true)
    leonida.text(nx + 22, top + high + 14, note, { size = 18, color = UI.warn })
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
  if bench then bench_no_npc() end
  if bench and bench.stage == "laps" then
    -- Not the frames a scan of the title's memory was in (the one under way and the next): its time is the
    -- mod's, not the title's.
    if (bench.skip or 0) > 0 then
      bench.skip = bench.skip - 1
    elseif bench.last and now > bench.last then
      bench.ms[#bench.ms + 1] = (now - bench.last) * 1000
    end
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
  indicator(now)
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
  "The game's own driving AI drives your vehicle. Braking hands the car back to you.")
if page.choice then
  choice_destination = page:choice("Destination", names(DESTINATIONS), destination, function(i)
    set_destination(i)
    keep("destination", keep_key(DESTINATIONS[destination].key))
  end,
    "Free roam wanders the roads; Map waypoint drives to the waypoint of the map and stops there.")
  choice_style = page:choice("Driving style", names(STYLES), style, function(i)
    set_style(i)
    keep("style", STYLES[style].name:lower())
    keep("speed", math.floor(STYLES[style].speed * 3.6 + 0.5))
  end,
    "Cautious stops for everything, Normal drives like the traffic, Aggressive passes and runs the lights.")
end
if page.number then
  number_speed = page:number("Max speed", math.floor(STYLES[style].speed * 3.6 + 0.5),
    { min = 20, max = 250, step = 5, decimals = 0, suffix = " km/h" }, function(value)
      set_speed(value)
      keep("speed", math.floor(STYLES[style].speed * 3.6 + 0.5))
    end)
end

-- The player's own key, if config.txt names one.
if config.key ~= "none" then
  leonida.on("key", function(key, down)
    if not down or key:lower() ~= config.key then return end
    if bench then bench_stop("Benchmark stopped") else set_on(not on) end
  end)
end

say("loaded: F4, Vehicles, Autopilot" .. (config.key ~= "none" and "; " .. config.key:upper() .. " on/off" or ""))
