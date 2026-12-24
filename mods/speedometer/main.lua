-- Speedometer: a dash in one of ten styles, shown only while the player is in a vehicle.
--
-- Speed: the title's own (GET_ENTITY_SPEED), asked every frame; until it answers, how far the player moved over the
-- last SPAN seconds. Gear and RPM: the vehicle's own gearbox and engine, through Mandy's VEHICLE_DASH (its offsets
-- are ViceHook's, 0x000NULL/vicehook, MIT); on an exe without it, estimated from the speed with a six-speed gearbox.
-- The engine light: on while the engine turns (its own speed above 200 rpm). Telltales: the indicators (blinking
-- arrows) and the headlights, read from the vehicle's lights component (VEHICLE_DASH and LIGHTS_DUMP).
-- There only while the player plays: gone in the menus, the cutscenes, a black screen (leonida.title_menu).
--   F4, Vehicles, Speedometer: on / off (off at the start), its style, km/h or mph, where it sits, its size.
--
-- Natives by their hashes: GTA VI NativeDB from ScriptHook VI by modpapi (CC BY 4.0), build 1.0.2.1.

local PLAYER_PED_ID            = 0x6471F11FF69D8A77
local GET_VEHICLE_PED_IS_USING = 0xE5D157829F6B52FE  -- ped (2 slots), flag -> vehicle (2 slots)
local GET_ENTITY_HEADING       = 0x91D0AAF83DCF226A  -- entity (2 slots) -> degrees
local GET_ENTITY_SPEED         = 0x5ACC207E04945AEF  -- entity (2 slots) -> metres a second (verified by the DB's authors)
local VEHICLE_DASH             = 0x4C454F4E44415348  -- Mandy's own ("LEONDASH"): vehicle (2 slots) -> gearbox, engine
local LIGHTS_DUMP              = 0x4C454F4E4C495445  -- Mandy's own ("LEONLITE"): vehicle, offset -> 256 bytes of its lights

local DEBUG = false      -- log the raw engine and dash answers every 2 s (for a test run)
local DEMO = nil         -- for a preview: what to show without a vehicle, { kmh =, gear =, rpm =, engine =, style =, ... }
local POLL = 0            -- seconds between two batches (who, what vehicle, its heading, speed, engine): every frame
local SPAN = 0.12         -- seconds of moves the speed is measured over
local BLINK = 0.8          -- seconds of one indicator blink, on then off (to match the title's)
local FADE = 6            -- how fast the dash fades in and out (per second)
local IDLE, REDLINE, TOP_RPM = 850, 6800, 8000
-- The gearbox: the speed (km/h) each gear tops out at; an upshift there, a downshift DOWN km/h lower.
local TOPS = { 40, 70, 105, 145, 190, 260 }
local DOWN = 10

local settings = { on = false, style = 1, mph = false, place = 1, scale = 1.0 }
local PLACES = { "Bottom right", "Bottom centre", "Right, middle" }
-- What the player chose on the page is kept for the next runs (a Mandy without `leonida.keep`: this run only).
local kept = leonida.kept or function() end
local keep = leonida.keep or function() end
settings.on = kept("on") == "true"
settings.style = tonumber(kept("style")) or settings.style  -- (kept within the styles there are, after them)
settings.mph = kept("mph") == "true"
settings.place = math.max(1, math.min(#PLACES, math.floor(tonumber(kept("place")) or settings.place)))
settings.scale = math.max(0.6, math.min(1.6, tonumber(kept("scale")) or settings.scale))
local function set(name, value)
  settings[name] = value
  keep(name, value)
end
for name in pairs(settings) do if DEMO and DEMO[name] ~= nil then settings[name] = DEMO[name] end end

local me, vehicle, heading, speed_ms, engine
local asked = {}
local polled = -1
local trail = {}          -- { t, x, y, z } of the last frames
local kmh, reverse = 0, false
local gear, rpm = 1, IDLE
local raw             -- the last answers of ENGINE_RUNNING and VEHICLE_DASH (DEBUG)
local real            -- the vehicle's own gearbox and engine: { gear = "R"/"N"/number, rpm = number or nil }
local alpha = 0
local last_frame, logged, blink_since

local function say(...) leonida.log("SPEEDOMETER", ...) end

local function ask()
  local list = { { PLAYER_PED_ID } }
  if me then list[#list + 1] = { GET_VEHICLE_PED_IS_USING, me[1], me[2], 0 } end
  if me and vehicle then
    list[#list + 1] = { GET_ENTITY_HEADING, vehicle[1], vehicle[2] }
    list[#list + 1] = { GET_ENTITY_SPEED, vehicle[1], vehicle[2] }
    list[#list + 1] = { VEHICLE_DASH, vehicle[1], vehicle[2] }
    list[#list + 1] = { LIGHTS_DUMP, vehicle[1], vehicle[2], 0x60 }  -- the light switch, in the batch's scratch
  end
  local ticket = leonida.natives(list)
  if ticket then asked[ticket] = { has_vehicle = me ~= nil, has_heading = me ~= nil and vehicle ~= nil } end
end

-- VEHICLE_DASH's four slots (all ones for a part the title does not give): slot 1 current gear | first forward
-- gear << 32, slot 2 reverse gear (-1: none) | gear count << 32, slot 3 engine speed | redline << 32 (f32, radians
-- a second), slot 4 idle | the lights' state word << 32 (40h headlights, 8000h left, 4000h right). Nil on an exe
-- without it. The lights' word, read while a player switched the modes: 40h lit, 80h high beam, 80000h
-- off, 8000h left, 4000h right; 100h/200h are the brake and reversing lamps, not the headlights.
local RAD_TO_RPM = 60 / (2 * math.pi)
local function low(v) local x = v & 0xFFFFFFFF; if x >= 0x80000000 then x = x - 0x100000000 end; return x end
local function high(v) return low(v >> 32) end
local function read_dash(slots, switch_word)
  if not slots then return nil end
  local out = {}
  if slots[1] ~= -1 and slots[2] ~= -1 then
    local now, first, back = low(slots[1]), high(slots[1]), low(slots[2])
    if back >= 0 and now == back then out.gear = "R"
    elseif now < first then out.gear = "N"
    else out.gear = now - first + 1 end
  end
  if slots[3] ~= -1 then
    local spin = leonida.bits_f32(slots[3] & 0xFFFFFFFF) * RAD_TO_RPM
    local red = leonida.bits_f32((slots[3] >> 32) & 0xFFFFFFFF) * RAD_TO_RPM
    if spin == spin and spin >= 0 and spin < 20000 then out.rpm = spin end
    if red == red and red >= 1500 and red < 20000 then out.redline = red end
  end
  if slots[4] and slots[4] ~= -1 and (slots[4] >> 32) ~= 0xFFFFFFFF then
    local word = (slots[4] >> 32) & 0xFFFFFFFF
    out.headlights = word & 0x40 ~= 0  -- lit
    out.high = word & 0x80 ~= 0        -- high beam
    -- The light switch, at +60h of the lights (its low byte, read while a player turned it): 0 automatic,
    -- 1 off, 2 on. The key goes automatic, off, low beam, high beam: the last two are both 2, told apart by 80h.
    local place = switch_word and (switch_word & 0xFF) or nil
    if place == nil or place > 2 then place = (word & 0x80000 ~= 0) and 1 or nil end
    out.auto = place == 0
    out.manual = place == 2
    if out.manual then out.headlights = true end
    out.left = word & 0x8000 ~= 0      -- SET_VEHICLE_INDICATOR_LIGHTS 1
    out.right = word & 0x4000 ~= 0     -- SET_VEHICLE_INDICATOR_LIGHTS 0
  end
  if out.gear == nil and out.rpm == nil and out.headlights == nil then return nil end
  return out
end

local function answers()
  for _, batch in ipairs(leonida.native_results()) do
    local what = asked[batch.id]
    asked[batch.id] = nil
    if what then
      local ped = batch[1]
      me = ped and ped[1] ~= 0 and { ped[1], ped[2] } or nil
      if what.has_vehicle then
        local using = batch[2]
        vehicle = me and using and using[1] ~= 0 and { using[1], using[2] } or nil
      end
      if what.has_heading and vehicle then
        local h = batch[3] and leonida.bits_f32(batch[3][1]) or nil
        heading = (h and h == h) and h or nil
        local s = batch[4] and leonida.bits_f32(batch[4][1]) or nil
        speed_ms = (s and s == s and s >= 0 and s < 250) and s or nil
        real = read_dash(batch[5], batch[6] and batch.scratch and batch.scratch[1])
        if real and real.rpm then engine = real.rpm > 200 else engine = nil end
        raw = { nil, batch[5] }
      elseif not vehicle then
        heading, speed_ms, engine, real = nil, nil, nil, nil
      end
    end
  end
end

-- The speed over the last SPAN seconds, and whether the move is backwards.
local function measure(now)
  local x, y, z = leonida.player_position()
  if not x then return end
  trail[#trail + 1] = { now, x, y, z }
  while #trail > 2 and now - trail[2][1] >= SPAN do table.remove(trail, 1) end
  local a = trail[1]
  local dt = now - a[1]
  if dt <= 0.02 then return end
  local dx, dy, dz = x - a[2], y - a[3], z - a[4]
  local v = math.sqrt(dx * dx + dy * dy + dz * dz) / dt * 3.6
  if v > 900 then trail = { { now, x, y, z } } return end    -- a teleport, not a speed
  kmh = speed_ms and speed_ms * 3.6 or v
  if heading and v > 3 then
    local r = math.rad(heading)
    reverse = (-math.sin(r)) * dx + math.cos(r) * dy < 0
  elseif v <= 3 then
    reverse = false
  end
end

-- The gearbox: the vehicle's own when Mandy gives it, else reckoned from the speed.
local function shift()
  if real and real.redline then
    REDLINE = real.redline
    TOP_RPM = math.max(8000, math.ceil(REDLINE / 1000 + 0.5) * 1000)
  end
  if real and real.gear then
    if real.gear == "R" then gear = 0 elseif real.gear == "N" then gear = -1 else gear = real.gear end
  elseif reverse then
    gear = 0
  else
    if gear < 1 then gear = 1 end
    while gear < #TOPS and kmh > TOPS[gear] do gear = gear + 1 end
    while gear > 1 and kmh < TOPS[gear - 1] - DOWN do gear = gear - 1 end
  end
  local want
  if real and real.rpm then
    want = real.rpm
  elseif gear == 0 then
    want = kmh / 30 * REDLINE
  elseif gear < 0 then
    want = IDLE
  else
    want = kmh / TOPS[math.min(gear, #TOPS)] * REDLINE
  end
  want = math.max(real and real.rpm and 0 or IDLE, math.min(TOP_RPM, want))
  if engine == false then want = 0 end
  rpm = rpm + (want - rpm) * (real and real.rpm and 0.7 or 0.5)
end

-- Drawing. A style draws in its own units from its top left corner: `put` is where that corner is on the screen and
-- how many pixels of a 1080-line picture a unit is. What does not change from frame to frame is drawn first: the
-- overlay then paints only what comes after it again.
local put = { x = 0, y = 0, k = 1 }
local PI, TAU, DEG = math.pi, 2 * math.pi, math.pi / 180
local WHITE, BLACK, RED, GREEN, BLUE = { 255, 255, 255 }, { 0, 0, 0 }, { 255, 72, 66 }, { 74, 222, 140 }, { 92, 168, 255 }
local ROUND = { cap = "round" }

local function clamp(v, lo, hi) return math.max(lo, math.min(hi, v)) end
local function mix(a, b, p) return { a[1] + (b[1] - a[1]) * p, a[2] + (b[2] - a[2]) * p, a[3] + (b[3] - a[3]) * p } end
local function ink(c, a) return { c[1], c[2], c[3], 255 * (a or 1) * alpha } end
local function white(a) return ink(WHITE, a) end
local function tone(r, g, b, a) return ink({ r, g, b }, a) end
local function polar(x, y, r, angle) return x + math.cos(angle) * r, y + math.sin(angle) * r end

local function X(x) return put.x + x * put.k end
local function Y(y) return put.y + y * put.k end
local function line(x0, y0, x1, y1, width, colour, round)
  leonida.line(X(x0), Y(y0), X(x1), Y(y1), width * put.k, colour, round and ROUND or nil)
end
local function arc(x, y, r, from, to, width, colour, round)
  leonida.arc(X(x), Y(y), r * put.k, from, to, width * put.k, colour, round and ROUND or nil)
end
local function disc(x, y, r, colour, blur) leonida.disc(X(x), Y(y), r * put.k, colour, blur and { blur = blur * put.k } or nil) end
-- `d` at (o.x, o.y), o.scale times as large; a gradient of its own is in the units of `d`.
local function path(d, o)
  o.x, o.y, o.scale = X(o.x or 0), Y(o.y or 0), put.k * (o.scale or 1)
  leonida.path(d, o)
end
-- `font`: "body" (the words and the small figures), "light" or "digital"; on the line y, by its middle, unless said.
local function text(s, x, y, size, colour, font, o)
  leonida.text(X(x), Y(y), s, { size = size * put.k, color = colour, font = font or "body",
    align = o and o.align or "center", base = o and o.base or "line", even = true })
end
local MIDDLE, LEFT, RIGHT = { base = "middle" }, { align = "left" }, { align = "right" }

-- Gradients: of a path, in its own units; down, around a place or out from it, in the style's.
local function linear(x0, y0, x1, y1, ...) return { linear = { x0, y0, x1, y1 }, stops = { ... } } end
local function down(y0, y1, ...) return linear(0, Y(y0), 0, Y(y1), ...) end
local function around(x, y, from, ...) return { conic = { X(x), Y(y), from }, stops = { ... } } end
local function out(x, y, r0, r1, ...) return { radial = { X(x), Y(y), r0 * put.k, r1 * put.k }, stops = { ... } } end

local function halo(x, y, r, colour, a)
  r, a = r * 0.8, a * 0.5
  disc(x, y, r, out(x, y, 0, r, { 0, ink(colour, a) }, { 1, ink(colour, 0) }))
end
local function shadow(d) path(d, { y = 8, fill = ink(BLACK, 0.46), blur = 24 }) end
-- The dark glass a dash is on: its shadow, the glass, a thread of light around it.
local function glass(d, h, top, bottom, edge)
  shadow(d)
  path(d, { fill = linear(0, 0, 0, h, { 0, top }, { 1, bottom }),
    stroke = linear(0, 0, 0, h, { 0, white((edge or 0.16) * 1.7) }, { 1, white((edge or 0.16) * 0.35) }), width = 1 })
end

-- Paths: a box with round corners (`left`: the radius of its left ones, `r` without), a polygon.
local function rounded(x, y, w, h, r, left)
  local l = left or r
  local c, e = r * 0.4477, l * 0.4477
  local x1, y1 = x + w, y + h
  return string.format("M%g %gH%gC%g %g %g %g %g %gV%gC%g %g %g %g %g %gH%gC%g %g %g %g %g %gV%gC%g %g %g %g %g %gZ",
    x + l, y, x1 - r, x1 - c, y, x1, y + c, x1, y + r, y1 - r, x1, y1 - c, x1 - c, y1, x1 - r, y1,
    x + l, x + e, y1, x, y1 - e, x, y1 - l, y + l, x, y + e, x + e, y, x + l, y)
end
local function polygon(points)
  local s = {}
  for i, p in ipairs(points) do s[i] = string.format("%s%.2f %.2f", i == 1 and "M" or "L", p[1], p[2]) end
  return table.concat(s) .. "Z"
end

-- The telltales, in a box of 24: thin strokes, as on a real cluster.
local LENS = "M13.2 5.6C18.2 5.6 21.6 8.3 21.6 12s-3.4 6.4-8.4 6.4c-1.2-1.9-1.8-4.1-1.8-6.4s.6-4.5 1.8-6.4z"
local ICONS = {
  low = LENS .. "M8.6 6.4 3.2 8.4M8 10.1 2.4 12.2M8 13.8 2.4 15.9M8.6 17.5 3.2 19.6",
  high = LENS .. "M8.6 6.6H3M8 10.2H2.2M8 13.8H2.2M8.6 17.4H3",
  left = "M10.6 5.2 3.4 12l7.2 6.8v-4.1h9.6V9.3h-9.6z",
  right = "M13.4 5.2 20.6 12l-7.2 6.8v-4.1H3.8V9.3h9.6z",
  engine = "M7.2 9.4h2.3l1.9-2h4.4v2h1.6l1.9 2h1.2v-1.6h1.7v7.4h-1.7v-1.6h-1.4l-2 2.4h-6.6l-2.3-2.4H7.2z"
    .. "M10.6 4.8h5.6M13.4 4.8v2.6M4 10.2v5M4 12.7h3.2",
}
ICONS.auto = ICONS.low .. "M14.1 15 16.4 9l2.3 6M14.9 13.2h3"
local function icon(name, x, y, size, colour, off)
  if colour then halo(x, y, size * 0.95, colour, 0.3) end
  local stroke = colour and ink(colour) or white(off or 0.26)
  path(ICONS[name], { x = x - size / 2, y = y - size / 2, scale = size / 24, stroke = stroke, width = 1.45, cap = "round",
    fill = colour and (name == "left" or name == "right") and stroke or nil })
end

-- What a style shows, reckoned once a frame by `dash`: `rev` and `red` are parts of the dial (0 to 1), `top` its
-- thousands, `pace` the part of the speed's own dial of `fastest`, `step` between two of its figures.
local now = {}
local function lamps(x, y, gap, size)
  icon("low", x - gap, y, size, now.low and GREEN)
  icon("high", x, y, size, now.high and BLUE)
  icon("auto", x + gap, y, size, now.auto and GREEN)
end
local function arrows(x0, x1, y, size)
  icon("left", x0, y, size, now.left and GREEN)
  icon("right", x1, y, size, now.right and GREEN)
end
local function motor(x, y, size) icon("engine", x, y, size, now.stopped and RED, 0.62) end
-- A colour, red past the redline; a dial's figure, brighter near the needle.
local function hot(c) return ink(now.hot and RED or c or WHITE) end
local function figure(i, off, near)
  if i * 1000 >= REDLINE then return ink(RED) end
  return white(math.abs(i - now.rev * now.top) < (near or 0.57) and 1 or off)
end
local function warm(base, u)
  if u >= now.red then return RED end
  if u > now.red - 0.14 then return mix(base, RED, (u - now.red + 0.14) / 0.14 * 0.6) end
  return base
end

-- Horizon: curved glass, the revs a wave under its edge.
local function bend(x) return 922 - math.sqrt(810000 - (x - 220) * (x - 220)) end
local HORIZON = (function()
  local s = { string.format("M0 %.2fQ2 %.2f 20 %.2f", bend(0) + 10, bend(14) - 14, bend(20) - 16) }
  for x = 20, 420, 10 do s[#s + 1] = string.format("L%d %.2f", x, bend(x) - 16) end
  s[#s + 1] = string.format("Q438 %.2f 440 %.2fL426 152Q422 172 398 172L42 172Q18 172 14 152Z", bend(426) - 14, bend(440) + 10)
  return table.concat(s)
end)()
local function horizon()
  local base, p = { 190, 222, 255 }, now.rev
  shadow(HORIZON)
  path(HORIZON, { fill = linear(0, 0, 0, 172, { 0, tone(24, 28, 38, 0.9) }, { 0.55, tone(11, 13, 19, 0.9) }, { 1, tone(6, 7, 11, 0.94) }),
    stroke = linear(0, 0, 440, 0, { 0, white(0.04) }, { 0.5, white(0.42) }, { 1, white(0.04) }), width = 1 })
  text(now.unit, 220, 140, 12, white(0.6))
  text(now.word, 70, 130, 11, white(0.55))
  text(now.thousands, 370, 130, 11, white(0.55))
  for i = 0, 96 do
    local u = i / 96
    local x, d = 30 + 380 * u, (u - p) * 96
    local wave, y, lit = math.exp(-d * d / 26), bend(30 + 380 * u) - 3, u <= p
    local colour
    if lit then colour = ink(mix(warm(base, u), WHITE, wave * 0.6), 0.45 + 0.55 * math.min(1, u / math.max(p, 0.01)) ^ 1.4)
    elseif u >= now.red then colour = ink(RED, 0.5)
    else colour = white(0.17 + wave * 0.4) end
    line(x, y, x, y + 9 + wave * 13, lit and 1.9 or 1.3, colour, true)
  end
  local x = 30 + 380 * p
  halo(x, bend(x) + 8, 34, warm(base, p), 0.34)
  for i = 0, now.top, now.every do
    x = 30 + 380 * i / now.top
    text(tostring(i), x, bend(x) + 35, 11, figure(i, 0.5))
  end
  text(now.speed, 220, 122, 68, white(), "light")
  text(now.gear, 70, 112, 42, hot(), "light")
  text(now.revs, 370, 112, 34, hot(), "light")
  lamps(220, 157, 35, 22)
  arrows(136, 304, 157, 20)
  motor(370, 155, 21)
end

-- Chrono: a watch's dial and its hand.
local STEEL = { { 0, 141, 146, 157 }, { 0.13, 42, 45, 53 }, { 0.27, 201, 206, 216 }, { 0.42, 58, 61, 70 }, { 0.5, 21, 23, 28 },
  { 0.6, 74, 78, 88 }, { 0.74, 214, 218, 226 }, { 0.88, 44, 47, 55 }, { 1, 141, 146, 157 } }
local function chrono()
  local x, y, base, from, sweep = 128, 128, { 236, 210, 164 }, 135 * DEG, 270 * DEG
  local at = from + sweep * now.rev
  disc(x, y + 8, 121, ink(BLACK, 0.52), 26)
  disc(x, y, 121, out(x, y - 26, 10, 146, { 0, tone(30, 32, 40, 0.95) }, { 0.7, tone(13, 14, 19, 0.95) }, { 1, tone(6, 6, 9, 0.97) }))
  local steel = {}
  for i, s in ipairs(STEEL) do steel[i] = { s[1], tone(s[2], s[3], s[4]) } end
  arc(x, y, 122, 0, TAU, 3, around(x, y, -90 * DEG, table.unpack(steel)))
  arc(x, y, 118, 0, TAU, 0.8, white(0.12))
  local n = now.top * 10
  local function tick(i, colour)
    local length = i % 10 == 0 and 13 or i % 5 == 0 and 9 or 5
    local a = from + sweep * i / n
    local x0, y0 = polar(x, y, 112, a)
    local x1, y1 = polar(x, y, 112 - length, a)
    line(x0, y0, x1, y1, i % 10 == 0 and 2 or 1.1, colour)
  end
  for i = 0, n do tick(i, i / n >= now.red and ink(RED, 0.65) or white(i % 10 == 0 and 0.75 or 0.34)) end
  for i = 0, now.top, now.every do
    local tx, ty = polar(x, y, 88, from + sweep * i / now.top)
    text(tostring(i), tx, ty, 15, i * 1000 >= REDLINE and ink(RED) or white(0.86), "light", MIDDLE)
  end
  text(now.unit, x, y + 30, 11, white(0.6))
  text(now.rpm .. " × 1000", x, y + 111, 9.5, white(0.5))
  for i = 0, math.floor(now.rev * n) do tick(i, ink(warm(base, i / n))) end
  local glow, hand = warm(base, now.rev), now.hot and RED or base
  local back = math.max(from, at - 34 * DEG)
  if at - back > 0.01 then
    arc(x, y, 81, back, at, 62, out(x, y, 50, 112, { 0, ink(glow, 0) }, { 1, ink(glow, 0.2) }))
  end
  local needle = "M62 -2.3L111 -.7V.7L62 2.3Z"
  path(needle, { x = x, y = y, rotate = at, fill = ink(hand, 0.8), blur = 9 })
  path(needle, { x = x, y = y, rotate = at, fill = ink(mix(hand, WHITE, 0.35)) })
  text(now.speed, x, y + 14, 56, white(), "light")
  lamps(x, y + 54, 32, 21)
  arrows(x - 33, x + 33, y - 46, 19)
  motor(x, y - 47, 20)
  text(now.gear, x, y + 97, 30, hot(base), "light")
end

-- Blade: a ribbon that rises, turns and widens, violet to pink. Its edge: { x, y, the way in, the part of its length }.
local BLADE = (function()
  local edge = { { 14, 168 }, { 45, 55 } }
  for i = 1, 16 do
    local t = i / 16
    local s = 1 - t
    edge[#edge + 1] = { s * s * 45 + 2 * s * t * 52 + t * t * 80, s * s * 55 + 2 * s * t * 30 + t * t * 30 }
  end
  edge[#edge + 1] = { 404, 30 }
  local length = 0
  for i, p in ipairs(edge) do
    local a, b = edge[math.max(1, i - 1)], edge[math.min(#edge, i + 1)]
    local dx, dy = b[1] - a[1], b[2] - a[2]
    local m = math.sqrt(dx * dx + dy * dy)
    if i > 1 then length = length + math.sqrt((p[1] - a[1]) ^ 2 + (p[2] - a[2]) ^ 2) end
    p[3], p[4], p[5] = -dy / m, dx / m, length
  end
  -- The two straight parts keep their own way in up to the curve.
  edge[2][3], edge[2][4] = edge[1][3], edge[1][4]
  edge[#edge - 1][3], edge[#edge - 1][4] = edge[#edge][3], edge[#edge][4]
  for _, p in ipairs(edge) do p[5] = p[5] / length end
  return edge
end)()
local function blade_at(u)
  for i = 2, #BLADE do
    local a, b = BLADE[i - 1], BLADE[i]
    if u <= b[5] or i == #BLADE then
      local t, p = clamp((u - a[5]) / (b[5] - a[5]), 0, 1), {}
      for j = 1, 5 do p[j] = a[j] + (b[j] - a[j]) * t end
      return p
    end
  end
end
local function blade_wide(p) return 5 + p[5] * 15 end
local function ribbon(from, to)
  local points = { blade_at(from) }
  for _, p in ipairs(BLADE) do if p[5] > from and p[5] < to then points[#points + 1] = p end end
  points[#points + 1] = blade_at(to)
  local all = {}
  for i, p in ipairs(points) do all[i] = p end
  for i = #points, 1, -1 do
    local p = points[i]
    all[#all + 1] = { p[1] + p[3] * blade_wide(p), p[2] + p[4] * blade_wide(p) }
  end
  return polygon(all)
end
local BLADE_GLASS = "M2 172L38 42Q44 18 72 18L408 18Q418 18 415 30L382 166Q378 182 360 182L12 182Q0 182 2 172Z"
local function blade()
  local violet, pink, p = { 139, 92, 246 }, { 244, 82, 160 }, now.rev
  shadow(BLADE_GLASS)
  path(BLADE_GLASS, { fill = linear(0, 0, 416, 182, { 0, tone(30, 24, 48, 0.92) }, { 0.5, tone(13, 12, 22, 0.92) }, { 1, tone(7, 7, 12, 0.94) }),
    stroke = white(0.1), width = 1 })
  path(ribbon(0, now.red), { fill = tone(42, 38, 60) })
  path(ribbon(now.red, 1), { fill = tone(82, 28, 40) })
  text(now.unit, 242, 132, 14, white(0.62), "body", LEFT)
  if p > 0.005 then
    -- Along the line from one end to the other, the turn (a third of the length) is a fifth of the way.
    local function along(u) return u < 0.33 and u * 0.6 or 0.198 + (u - 0.33) * 1.197 end
    local bend = math.min(0.33, now.red * 0.6)
    path(ribbon(0, math.min(p, now.red)), { fill = linear(14, 168, 404, 30, { 0, ink(violet) },
      { along(bend), ink(mix(violet, pink, bend / now.red)) }, { along(now.red), ink(pink) }) })
    if p > now.red then path(ribbon(now.red, p), { fill = ink(RED) }) end
    -- White at its head.
    local tail = math.max(0, p - 0.07)
    local a, b = blade_at(tail), blade_at(p)
    path(ribbon(tail, p), { fill = linear(a[1], a[2], b[1], b[2], { 0, white(0) }, { 1, white(0.75) }) })
  end
  local head = blade_at(p)
  local half = blade_wide(head) / 2
  halo(head[1] + head[3] * half, head[2] + head[4] * half, 40, p >= now.red and RED or mix(violet, pink, math.min(1, p / now.red)), 0.5)
  for i = 0, now.top, now.every do
    local q = blade_at(i / now.top)
    local d = blade_wide(q) + 12
    text(tostring(i), q[1] + q[3] * d - (i == now.top and 3 or 0), q[2] + q[4] * d, 12, figure(i, 0.58), "body", MIDDLE)
  end
  text(now.speed, 232, 132, 74, white(), "light", RIGHT)
  text(now.revs .. " " .. now.thousands, 242, 112, 11.5, white(0.62), "body", LEFT)
  text(now.gear, 362, 130, 54, hot(mix(pink, WHITE, 0.45)), "light")
  lamps(180, 160, 36, 23)
  arrows(98, 262, 160, 21)
  motor(342, 160, 22)
end

-- Duo: two arcs that face each other, the revs and the speed.
local DUO = rounded(4, 2, 392, 204, 102)
local function duo()
  local y, r, open = 104, 88, 66 * DEG
  glass(DUO, 208, tone(26, 28, 33, 0.86), tone(8, 9, 12, 0.92), 0.13)
  local function side(x, at, part, colour, last, step, red, name)
    arc(x, y, r, at(0), at(1), 7, white(0.13), true)
    if red then arc(x, y, r, at(red), at(1), 7, ink(RED, 0.55), true) end
    if part > 0.004 then
      arc(x, y, r, at(0), at(part), 7, down(y + 90, y - 90, { 0, ink(colour, 0.35) }, { 1, ink(colour) }), true)
    end
    local hx, hy = polar(x, y, r, at(part))
    halo(hx, hy, 22, colour, 0.5)
    disc(hx, hy, 4.6, white())
    for v = 0, last, step do
      local tx, ty = polar(x, y, r - 18, at(v / last))
      text(tostring(v), tx, ty, 11.5, name(v, v / last), "body", MIDDLE)
    end
  end
  text(now.unit, 200, 136, 12, white(0.6))
  side(107, function(u) return PI - open + 2 * open * u end, now.rev, warm({ 150, 205, 255 }, now.rev), now.top, now.every, now.red,
    function(v) return figure(v, 0.55, 0.64) end)
  side(293, function(u) return open - 2 * open * u end, now.pace, WHITE, now.fastest, now.step, nil,
    function(_, u) return white(math.abs(u - now.pace) < 0.08 and 1 or 0.55) end)
  text(now.speed, 200, 118, 62, white(), "light")
  arrows(152, 248, 42, 22)
  text(now.gear, 200, 54, 32, hot(), "light")
  lamps(184, 163, 32, 22)
  motor(250, 163, 21)
  text(now.revs .. " " .. now.thousands, 200, 190, 11, white(0.62))
end

-- Orbit: a ring of blue ice for the revs, a thread inside it for the speed.
local function orbit()
  local x, y, r, from, sweep = 116, 116, 99, 135 * DEG, 270 * DEG
  disc(x, y + 8, 113, ink(BLACK, 0.46), 24)
  disc(x, y, 113, down(0, 232, { 0, tone(24, 30, 42, 0.88) }, { 1, tone(6, 8, 13, 0.94) }))
  arc(x, y, 113, 0, TAU, 1, down(0, 232, { 0, white(0.27) }, { 1, white(0.056) }))
  arc(x, y, r, from, from + sweep, 8, white(0.09), true)
  arc(x, y, r, from + sweep * now.red, from + sweep, 8, ink(RED, 0.5), true)
  arc(x, y, 88, from, from + sweep, 1.4, white(0.13))
  text(now.unit, x, y + 30, 11, white(0.6))
  -- The gradient goes on a little before the ring's start, for its round end.
  local function turn(u) return (0.15 + sweep * u) / TAU end
  local at = from + sweep * now.rev
  arc(x, y, r, from, at, 8, around(x, y, from - 0.15, { 0, tone(38, 74, 170) }, { turn(now.red * 0.5), tone(86, 160, 246) },
    { turn(now.red - 0.02), tone(206, 236, 255) }, { turn(now.red), tone(255, 120, 110) }, { turn(1), ink(RED) }, { 0.9, ink(RED) },
    { 0.95, tone(38, 74, 170) }), true)
  local hx, hy = polar(x, y, r, at)
  disc(hx, hy, 3, white())
  if now.pace > 0.002 then arc(x, y, 88, from, from + sweep * now.pace, 1.4, white(0.85)) end
  for i = 0, now.top, now.every do
    local tx, ty = polar(x, y, 75, from + sweep * i / now.top)
    text(tostring(i), tx, ty, 11, figure(i, 0.5), "body", MIDDLE)
  end
  arrows(x - 30, x + 30, y - 42, 19)
  motor(x, y - 43, 20)
  text(now.speed, x, y + 14, 54, white(), "light")
  lamps(x, y + 51, 30, 20)
  text(now.revs .. " × 1000", x, y + 75, 10.5, white(0.6))
  text(now.gear, x, y + 102, 24, hot())
end

-- Cockpit: a race car's, the gear large in the middle under a row of shift lights.
local COCKPIT = "M18 0H366L384 18V122L350 156H34L0 122V18Z"
local function cockpit()
  glass(COCKPIT, 156, tone(28, 29, 33, 0.92), tone(6, 6, 8, 0.95))
  local n, l = 16, 340 / 16
  local function light(i, part, colour)
    local x, w = 24 + i * l, (l - 5) * part
    path(string.format("M%.2f 14H%.2fL%.2f 24H%.2fZ", x + 4, x + 4 + w, x + w, x), { fill = colour })
  end
  local function zone(i) return (i + 0.5) / n >= now.red and 2 or (i + 0.5) / n >= now.red - 0.19 and 1 or 0 end
  for i = 0, n - 1 do light(i, 1, zone(i) == 2 and ink(RED, 0.3) or white(0.12)) end
  for _, x in ipairs({ 148, 235 }) do
    path("M0 48H1V122H0Z", { x = x, fill = linear(0, 48, 0, 122, { 0, white(0) }, { 0.5, white(0.28) }, { 1, white(0) }) })
  end
  text(now.unit, 84, 116, 12, white(0.6))
  text(now.rpm, 300, 116, 12, white(0.6))
  for i = now.every, now.top - 1, now.every do
    text(tostring(i), 22 + 340 * i / now.top, 38, 10.5, i * 1000 >= REDLINE - 500 and ink(RED) or white(0.5), "digital")
  end
  for i = 0, n - 1 do
    local part = clamp(now.rev * n - i, 0, 1)
    if part > 0.02 then light(i, part, ink(zone(i) == 2 and RED or zone(i) == 1 and { 255, 176, 64 } or { 238, 242, 250 })) end
  end
  text(now.gear, 192, 113, 80, hot(), "digital")
  text(now.speed, 84, 99, 48, white(), "digital")
  text((tostring(math.floor(rpm / 50 + 0.5) * 50):gsub("(%d)(%d%d%d)$", "%1 %2")), 300, 97, 38, hot(), "digital")
  lamps(192, 137, 34, 22)
  arrows(108, 276, 137, 20)
  motor(316, 136, 21)
end

-- Ribbon: the revs scroll under a mark that stays.
local RIBBON = rounded(0, 0, 372, 170, 24)
local function scroll()
  local m, mint, per, v = 186, { 120, 232, 208 }, 56, rpm / 1000
  glass(RIBBON, 170, tone(18, 32, 36, 0.88), tone(6, 9, 12, 0.94))
  text(now.unit, m, 133, 12, white(0.6))
  text(now.word, 64, 128, 11, white(0.55))
  text(now.thousands, 308, 128, 11, white(0.55))
  for i = math.max(0, math.ceil((v - 3.1) * 10)), math.min(now.top * 10, math.floor((v + 3.1) * 10)) do
    local u = i / 10
    local x = m + (u - v) * per
    local d = math.abs(x - m) / (m - 14)
    if d < 1 then
      local a, major, red = (1 - d) ^ 0.8, i % 10 == 0, u * 1000 >= REDLINE
      local colour = red and ink(RED, a) or u <= v and ink(mix(mint, WHITE, 0.25), a) or white(a * 0.42)
      line(x, 14, x, 14 + (major and 17 or i % 5 == 0 and 12 or 7), major and 2 or 1.3, colour, true)
      if major then text(tostring(i // 10), x, 49, 14, red and ink(RED, a) or white(a * (d < 0.12 and 1 or 0.66))) end
    end
  end
  path("M180 2H192L186 10Z", { fill = hot(mint) })
  line(m, 8, m, 33, 2.2, hot(mint), true)
  text(now.speed, m, 116, 62, white(), "light")
  text(now.gear, 64, 110, 42, hot(), "light")
  text(now.revs, 308, 110, 34, hot(), "light")
  lamps(m, 152, 34, 21)
  arrows(m - 82, m + 82, 152, 20)
  motor(308, 151, 20)
end

-- Wings: the revs open two wings, rose gold.
local WINGS = "M24 4Q218 24 412 4Q440 3 431 30L394 122Q380 158 338 158H98Q56 158 42 122L5 30Q-4 3 24 4Z"
local function wings()
  local m, gold, n = 218, { 238, 186, 156 }, 20
  glass(WINGS, 158, tone(40, 31, 29, 0.9), tone(11, 9, 10, 0.94))
  local function feather(i, part, colour)
    local h, y = (12 + i * 1.9) * part, 88 - i * 1.25
    for side = -1, 1, 2 do
      local x = m + side * (78 + i * 6.1)
      line(x, y, x + side * 3.2 * part, y - h, 2.7, colour, true)
    end
  end
  local function red(i) return (i + 0.5) / n >= now.red end
  for i = 0, n - 1 do feather(i, 1, red(i) and ink(RED, 0.34) or white(0.14)) end
  text(now.unit, m, 107, 12, white(0.6))
  text("× 1000", 344, 150, 9.5, white(0.55))
  for i = 0, n - 1 do
    local part = clamp(now.rev * n - i, 0, 1)
    if part > 0.02 then feather(i, part, ink(red(i) and RED or mix(gold, { 255, 244, 236 }, math.max(0, 0.55 - i * 0.03)))) end
  end
  for i = 2, now.top - 1, 2 do
    local j = i * n / now.top
    for side = -1, 1, 2 do text(tostring(i), m + side * (78 + j * 6.1), 103 - j * 1.25, 10.5, figure(i, 0.5, 0.6)) end
  end
  motor(m, 28, 19)
  text(now.speed, m, 90, 60, white(), "light")
  lamps(m, 135, 33, 21)
  arrows(m - 78, m + 78, 135, 20)
  text(now.gear, 92, 142, 34, hot(gold), "light")
  text(now.revs, 344, 138, 24, hot(), "light")
end

-- Crystal: a cut stone, the revs along five of its sides.
local function hexagon(r)
  local points = {}
  for i = 2, 7 do points[#points + 1] = { polar(128, 108, r, i * 60 * DEG) } end
  return points
end
local CRYSTAL, CRYSTAL_RING, CRYSTAL_FIGURES = hexagon(118), hexagon(104), hexagon(87)
local CRYSTAL_GLASS = polygon(CRYSTAL)
-- The place at `u` (0 to 5) of the five sides.
local function side_at(points, u)
  local i = math.min(4, math.floor(u))
  local a, b, t = points[i + 1], points[i + 2], u - i
  return a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t
end
local function crystal()
  local x, y, amber, n = 128, 108, { 255, 200, 84 }, now.top
  glass(CRYSTAL_GLASS, 212, tone(33, 31, 28, 0.9), tone(9, 9, 10, 0.95))
  for i, a in ipairs({ 0.012, 0.05, 0.075, 0.055, 0.02 }) do
    path(polygon({ { x, y }, CRYSTAL[i], CRYSTAL[i + 1] }), { fill = white(a) })
  end
  -- Each thousand is a piece, 4 units from the next; a side is 104 units long.
  local gap = 4 / 104
  local piece = (5 - (n - 1) * gap) / n
  local function facet(i, part, colour)
    local from = i * (piece + gap)
    local to = from + piece * part
    local px, py = side_at(CRYSTAL_RING, from)
    local d = { string.format("M%.2f %.2f", px, py) }
    for corner = math.floor(from) + 1, 5 do
      if corner < to then d[#d + 1] = string.format("L%.2f %.2f", side_at(CRYSTAL_RING, corner)) end
    end
    d[#d + 1] = string.format("L%.2f %.2f", side_at(CRYSTAL_RING, to))
    path(table.concat(d), { stroke = colour, width = 6 })
  end
  local function red(i) return (i + 0.5) / n >= now.red end
  for i = 0, n - 1 do facet(i, 1, red(i) and ink(RED, 0.42) or white(0.11)) end
  text(now.unit, x, y + 35, 11.5, white(0.6))
  for i = 0, n - 1 do
    local part = clamp(now.rev * n - i, 0, 1)
    if part > 0.02 then
      facet(i, part, (red(i) or now.hot) and ink(RED) or linear(24, 0, 232, 0, { 0, tone(214, 140, 40) }, { 1, tone(255, 226, 150) }))
    end
  end
  for i = 0, n, now.every do
    local tx, ty = side_at(CRYSTAL_FIGURES, i / n * 5)
    text(tostring(i), tx, ty, 11, figure(i, 0.5, 0.55), "digital", MIDDLE)
  end
  text(now.gear, x, y - 36, 30, hot(amber), "digital")
  arrows(x - 36, x + 36, y - 47, 20)
  text(now.speed, x, y + 19, 56, white(), "digital")
  lamps(x, y + 56, 31, 20)
  motor(x - 22, y + 82, 19)
  text(now.revs, x + 16, y + 87, 15, hot({ 217, 217, 217 }), "digital")
end

-- Ivory: a cream dial with a red hand, the rest on a dark glass beside it.
local IVORY = rounded(96, 30, 250, 132, 26, 0)
local function ivory()
  local x, y, from, sweep, black, brown = 96, 96, 135 * DEG, 270 * DEG, { 33, 29, 24 }, { 107, 98, 82 }
  local red = { 200, 53, 43 }
  glass(IVORY, 192, tone(30, 29, 30, 0.92), tone(9, 9, 10, 0.95))
  disc(x, y + 7, 92, ink(BLACK, 0.55), 24)
  disc(x, y, 92, out(x - 12, y - 22, 8, 118, { 0, tone(246, 240, 226) }, { 0.7, tone(230, 220, 199) }, { 1, tone(205, 193, 168) }))
  arc(x, y, 93, 0, TAU, 3.4, down(0, 192, { 0, tone(243, 244, 246) }, { 0.45, tone(109, 112, 120) }, { 0.55, tone(185, 188, 196) }, { 1, tone(60, 63, 70) }))
  arc(x, y, 83, from + sweep * now.red, from + sweep, 5, ink(red))
  for i = 0, now.top * 5 do
    local a, major = from + sweep * i / (now.top * 5), i % 5 == 0
    local x0, y0 = polar(x, y, 86, a)
    local x1, y1 = polar(x, y, major and 74 or 80, a)
    line(x0, y0, x1, y1, major and 2 or 1, ink(black))
  end
  for i = 0, now.top, now.every do
    local tx, ty = polar(x, y, 61, from + sweep * i / now.top)
    text(tostring(i), tx, ty, 16, ink(i * 1000 >= REDLINE and red or black), "body", MIDDLE)
  end
  text("× 1000", x, y + 44, 9.5, ink(brown))
  text(now.rpm, x, y + 55, 9.5, ink(brown))
  text(now.unit, 262, 129, 11.5, white(0.6))
  local hand, at = "M-6 -2.6L79 -.8V.8L-6 2.6Z", from + sweep * now.rev
  path(hand, { x = x, y = y + 3, rotate = at, fill = ink(BLACK, 0.35), blur = 5 })
  path(hand, { x = x, y = y, rotate = at, fill = tone(210, 56, 45) })
  disc(x, y, 24, down(y - 24, y + 24, { 0, tone(58, 58, 62) }, { 1, tone(18, 18, 20) }))
  arc(x, y, 24, 0, TAU, 1, white(0.25))
  text(now.gear, x, y, 27, ink(now.hot and { 255, 106, 94 } or WHITE), "light", MIDDLE)
  arrows(212, 312, 54, 20)
  motor(262, 53, 21)
  text(now.speed, 262, 113, 54, white(), "light")
  lamps(262, 147, 34, 21)
end

-- The styles: their names on the page, what draws them, how wide and high they are.
local STYLES = {
  { "Horizon", horizon, 440, 172 }, { "Chrono", chrono, 256, 256 }, { "Blade", blade, 416, 182 }, { "Duo", duo, 400, 208 },
  { "Orbit", orbit, 232, 232 }, { "Cockpit", cockpit, 384, 156 }, { "Ribbon", scroll, 372, 170 }, { "Wings", wings, 436, 158 },
  { "Crystal", crystal, 256, 214 }, { "Ivory", ivory, 346, 192 },
}
settings.style = clamp(math.floor(settings.style), 1, #STYLES)
-- How many pixels of a 1080-line picture a style's unit is at 100 %.
local UNIT = 0.8

-- The title's own menus (pause, map, shop, wheel) are never behind the dash (a Mandy without it: cannot tell).
local title_menu = leonida.title_menu or function() return false end

-- The menu's language (a Mandy without `leonida.tr`: English).
local tr = leonida.tr or function(text) return text end

local function dash()
  local style = STYLES[settings.style]
  local k = settings.scale * UNIT
  local w, h = style[3] * k, style[4] * k
  local x, y = 1920 - w - 34, 1080 - h - 30
  if settings.place == 2 then x = (1920 - w) / 2
  elseif settings.place == 3 then y = (1080 - h) / 2 end
  put.x, put.y, put.k = math.floor(x + 0.5), math.floor(y + 0.5), k

  now.unit = settings.mph and "mph" or "km/h"
  local value = settings.mph and kmh / 1.609344 or kmh
  now.speed = string.format("%d", math.floor(value + 0.5))
  now.fastest, now.step = settings.mph and 180 or 280, settings.mph and 30 or 40
  now.pace = clamp(value / now.fastest, 0, 1)
  now.gear = gear == 0 and "R" or ((gear < 0 or (not (real and real.gear) and kmh < 1)) and "N" or tostring(gear))
  now.top = TOP_RPM // 1000
  now.every = now.top > 10 and 2 or 1
  now.rev, now.red, now.hot = clamp(rpm / TOP_RPM, 0, 1), clamp(REDLINE / TOP_RPM, 0.15, 0.98), rpm >= REDLINE
  -- The language's decimal mark, and its words.
  now.revs = (string.format("%.1f", rpm / 1000):gsub("%.", (tr("(0.0)"):gsub("[(0)]", ""))))
  now.word, now.rpm = tr("gear"), tr("rpm")
  now.thousands = "× 1000 " .. now.rpm
  now.stopped = engine == false

  -- The blink starts lit when an indicator comes on, so it starts with the car's own; BLINK is one on-and-off.
  local left, right = real and real.left, real and real.right
  local t = leonida.time()
  if not (left or right) then blink_since = nil elseif not blink_since then blink_since = t end
  local blink = blink_since and (t - blink_since) % BLINK < BLINK * 0.5
  now.left, now.right = left and blink, right and blink
  -- Low beams lit in automatic too, as on a real dash.
  now.high, now.auto = real and real.high, real and real.auto
  now.low = real and real.headlights and not real.high
  style[2]()
end

leonida.on("frame", function()
  local now = leonida.time()
  answers()
  if not settings.on and alpha <= 0 then return end  -- off: the title is asked nothing, nothing is drawn
  if DEMO then
    kmh, gear, rpm, engine, real, alpha = DEMO.kmh, DEMO.gear, DEMO.rpm, DEMO.engine, DEMO, 1
    return dash()
  end
  if now - polled >= POLL then
    polled = now
    ask()
  end
  measure(now)
  shift()
  if DEBUG and vehicle and now - (logged or -10) >= 2 then
    logged = now
    local function slots(t) if not t then return "nil" end local s = {} for i = 1, math.min(4, #t) do s[#s + 1] = string.format("%016x", t[i]) end return table.concat(s, " ") end
    say(string.format("kmh %.1f gear %s rpm %.0f engine %s lights %s L %s R %s | raw dash %s", kmh, tostring(gear), rpm, tostring(engine), tostring(real and real.headlights), tostring(real and real.left), tostring(real and real.right), slots(raw and raw[2])))
  end
  local dt = math.min(0.1, math.max(0, now - (last_frame or now)))
  last_frame = now
  local shown = settings.on and vehicle ~= nil and not title_menu()
  alpha = math.max(0, math.min(1, alpha + (shown and FADE or -FADE) * dt))
  if alpha > 0.01 then dash() end
end)

local page = leonida.menu.page("Speedometer")
page:toggle("Speedometer", settings.on, function(value) set("on", value) end,
  "A dash with the speed, the gear and the revs, shown only while you are in a vehicle.")
if page.choice then
  local names = {}
  for i, style in ipairs(STYLES) do names[i] = style[1] end
  page:choice("Style", names, settings.style, function(i) set("style", i) end, "What the dash looks like.")
  page:choice("Unit", { "km/h", "mph" }, settings.mph and 2 or 1, function(i) set("mph", i == 2) end,
    "Kilometres or miles an hour.")
  page:choice("Position", PLACES, settings.place, function(i) set("place", i) end,
    "Where the dash sits on the screen.")
end
if page.number then
  page:number("Size", settings.scale * 100, { min = 60, max = 160, step = 10, decimals = 0, suffix = " %" },
    function(value) set("scale", value / 100) end, "How big the dash is.")
end

say("loaded: shown in a vehicle; F4, Vehicles, Speedometer")
