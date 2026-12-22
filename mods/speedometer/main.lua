-- Speedometer: a modern, RP-style dash, shown only while the player is in a vehicle.
--
-- Speed: the title's own (GET_ENTITY_SPEED), asked every frame; until it answers, how far the player moved over the
-- last SPAN seconds. Gear and RPM: the vehicle's own gearbox and engine, through Mandy's VEHICLE_DASH (its offsets
-- are ViceHook's, 0x000NULL/vicehook, MIT); on an exe without it, estimated from the speed with a six-speed gearbox.
-- The engine light: on while the engine turns (its own speed above 200 rpm). Telltales: the indicators (blinking
-- arrows) and the headlights, read from the vehicle's lights component (VEHICLE_DASH and LIGHTS_DUMP).
--   F4, Vehicles, Speedometer: on / off (off at the start), km/h or mph, where it sits, its size.
--
-- Natives by their hashes: GTA VI NativeDB from ScriptHook VI by modpapi (CC BY 4.0), build 1.0.2.1.

local PLAYER_PED_ID            = 0x6471F11FF69D8A77
local GET_VEHICLE_PED_IS_USING = 0xE5D157829F6B52FE  -- ped (2 slots), flag -> vehicle (2 slots)
local GET_ENTITY_HEADING       = 0x91D0AAF83DCF226A  -- entity (2 slots) -> degrees
local GET_ENTITY_SPEED         = 0x5ACC207E04945AEF  -- entity (2 slots) -> metres a second (verified by the DB's authors)
local VEHICLE_DASH             = 0x4C454F4E44415348  -- Mandy's own ("LEONDASH"): vehicle (2 slots) -> gearbox, engine
local LIGHTS_DUMP              = 0x4C454F4E4C495445  -- Mandy's own ("LEONLITE"): vehicle, offset -> 256 bytes of its lights

local DEBUG = false      -- log the raw engine and dash answers every 2 s (for a test run)
local POLL = 0            -- seconds between two batches (who, what vehicle, its heading, speed, engine): every frame
local SPAN = 0.12         -- seconds of moves the speed is measured over
local BLINK = 0.8          -- seconds of one indicator blink, on then off (to match the title's)
local FADE = 6            -- how fast the dash fades in and out (per second)
local IDLE, REDLINE, TOP_RPM = 850, 6800, 8000
-- The gearbox: the speed (km/h) each gear tops out at; an upshift there, a downshift DOWN km/h lower.
local TOPS = { 40, 70, 105, 145, 190, 260 }
local DOWN = 10

local settings = { on = false, mph = false, place = 1, scale = 1.0 }
local PLACES = { "Bottom right", "Bottom centre", "Right, middle" }
-- What the player chose on the page is kept for the next runs (a Mandy without `leonida.keep`: this run only).
local kept = leonida.kept or function() end
local keep = leonida.keep or function() end
settings.on = kept("on") == "true"
settings.mph = kept("mph") == "true"
settings.place = math.max(1, math.min(#PLACES, math.floor(tonumber(kept("place")) or settings.place)))
settings.scale = math.max(0.6, math.min(1.6, tonumber(kept("scale")) or settings.scale))
local function set(name, value)
  settings[name] = value
  keep(name, value)
end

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

-- Drawing (1080-line coordinates). Rounded boxes are made of a few rows at each corner.
local function rgba(r, g, b, a) return { r, g, b, math.floor(a * alpha + 0.5) } end
local function hex(r, g, b, a) return string.format("#%02X%02X%02X%02X", r, g, b, math.floor(a * alpha + 0.5)) end

local function box(x, y, w, h, r, colour)
  if r <= 0 then leonida.rect(x, y, w, h, colour) return end
  leonida.rect(x, y + r, w, h - 2 * r, colour)
  local rows = math.max(2, math.ceil(r))       -- one row a pixel: smooth corners
  local row_h = r / rows
  for i = 0, rows - 1 do
    local yy = r - (i + 0.5) * row_h
    local inset = r - math.sqrt(math.max(0, r * r - yy * yy))
    leonida.rect(x + inset, y + i * row_h, w - 2 * inset, row_h + 0.5, colour)
    leonida.rect(x + inset, y + h - (i + 1) * row_h - 0.5, w - 2 * inset, row_h + 0.5, colour)
  end
end

-- The RPM bar's colour: light blue, then amber near the redline, red past it.
local function rpm_colour(r, a)
  if r >= REDLINE then return rgba(0xef, 0x44, 0x44, a) end
  if r >= REDLINE - 1300 then return rgba(0xfb, 0xbf, 0x24, a) end
  return rgba(0x7d, 0xd3, 0xfc, a)
end

-- The menu's language (a Mandy without `leonida.tr`: English), and about how wide a word is, for a size of 1.
local tr = leonida.tr or function(text) return text end
local function word_width(text)
  local w = 0
  for _, c in utf8.codes(text) do w = w + (c >= 0x2E80 and 1 or 0.64) end
  return w
end

local function dash()
  local s = settings.scale
  local w, h = 320 * s, 148 * s
  local x, y
  if settings.place == 2 then
    x, y = (1920 - w) / 2, 1080 - h - 28 * s
  elseif settings.place == 3 then
    x, y = 1920 - w - 36 * s, (1080 - h) / 2
  else
    x, y = 1920 - w - 36 * s, 1080 - h - 40 * s
  end
  local value = settings.mph and kmh / 1.609344 or kmh
  local red = rpm >= REDLINE
  local muted, dim, white = hex(0x9a, 0xa3, 0xc0, 255), hex(0x6b, 0x72, 0x8e, 255), hex(0xf5, 0xf7, 0xff, 255)
  local redtext = hex(0xef, 0x44, 0x44, 255)

  -- Card: a soft shadow, the body, an accent line on top that turns red at the redline.
  box(x - 2 * s, y + 3 * s, w + 4 * s, h + 2 * s, 16 * s, rgba(0, 0, 0, 90))
  box(x, y, w, h, 14 * s, rgba(0x0b, 0x0d, 0x14, 210))
  leonida.rect(x + 18 * s, y, w - 36 * s, 2 * s, red and rgba(0xef, 0x44, 0x44, 240) or rgba(0x7d, 0xd3, 0xfc, 200))

  -- Gear, in its own tile on the left.
  local gx, gy, gs = x + 16 * s, y + 14 * s, 58 * s
  box(gx, gy, gs, gs, 10 * s, rgba(0x1a, 0x1e, 0x2c, 255))
  local g = gear == 0 and "R" or ((gear < 0 or (not (real and real.gear) and kmh < 1)) and "N" or tostring(gear))
  local gc = gear == 0 and hex(0xfb, 0xbf, 0x24, 255) or (red and redtext or white)
  leonida.text(gx + gs / 2 - 11 * s, gy + 4 * s, g, { size = 40 * s, color = gc })
  local word = tr("GEAR")
  leonida.text(gx + gs / 2 - word_width(word) * 11 * s / 2, gy + gs + 2 * s, word, { size = 11 * s, color = dim })

  -- The speed, big, right-aligned; dimmed leading zeros like a digital dash; the unit and the revs beside it.
  local digits = string.format("%d", math.floor(value + 0.5))
  local big = 64 * s
  local digit_w = big * 0.56
  local col_r = x + 214 * s
  local pad = string.rep("0", math.max(0, 3 - #digits))
  local tx = col_r - (#pad + #digits) * digit_w
  if #pad > 0 then leonida.text(tx, y + 4 * s, pad, { size = big, color = hex(0xff, 0xff, 0xff, 34) }) end
  leonida.text(tx + #pad * digit_w, y + 4 * s, digits, { size = big, color = white })
  leonida.text(x + 226 * s, y + 18 * s, settings.mph and "MPH" or "KM/H", { size = 17 * s, color = muted })
  leonida.text(x + 226 * s, y + 42 * s, string.format("%.1f", rpm / 1000), { size = 15 * s, color = red and redtext or muted })
  leonida.text(x + 256 * s, y + 45 * s, tr("x1000 RPM"), { size = 10 * s, color = dim })
  if engine ~= nil then
    leonida.text(x + 226 * s, y + 61 * s, "●", { size = 12 * s, color = engine and hex(0x34, 0xd3, 0x99, 255) or redtext })
    leonida.text(x + 240 * s, y + 63 * s, tr(engine and "ENGINE ON" or "ENGINE OFF"), { size = 11 * s, color = muted })
  end

  -- Telltales, in one row in the middle of the dash: the left indicator, the three headlight lamps (low beam,
  -- high beam, automatic; only the one in use lit), the right indicator. Glyphs of Segoe UI only, so they are
  -- smooth: the low beam's slanted rays are small dots laid close on a slope (6 px, the smallest text).
  if real and real.headlights ~= nil then
    -- The blink starts lit when an indicator comes on, so it starts with the car's own; BLINK is one on-and-off.
    local now_t = leonida.time()
    if (real.left or real.right) and not blink_since then blink_since = now_t
    elseif not (real.left or real.right) then blink_since = nil end
    local blink = blink_since and ((now_t - blink_since) % BLINK) < BLINK * 0.5
    local k = 1.25 * s
    local cx, ty = x + w / 2, y + 86 * s
    local green, blue, off = hex(0x34, 0xd3, 0x99, 255), hex(0x60, 0xa5, 0xfa, 255), hex(0x2a, 0x30, 0x42, 255)
    local function d_lamp(lx, colour) leonida.text(lx + 7 * k, ty - 2 * k, "D", { size = 13 * k, color = colour }) end
    local function low_beam(lx, colour)
      for i = 0, 2 do
        for j = 0, 10 do
          leonida.text(lx + (0.6 + j * 0.5) * k, ty + (-2.2 + i * 3.4 + j * 0.25) * k, "•", { size = 6 * s, color = colour })
        end
      end
      d_lamp(lx, colour)
    end
    local function high_beam(lx, colour)
      leonida.text(lx, ty - 3 * k, "≡", { size = 13 * k, color = colour })
      d_lamp(lx, colour)
    end
    local on = real.headlights
    local high, auto = real.high, real.auto
    leonida.text(cx - 72 * k, ty - 2 * k, "◄", { size = 13 * k, color = (real.left and blink) and green or off })
    low_beam(cx - 44 * k, (on and not high) and green or off)  -- low beams lit (in automatic too, as a real dash)
    high_beam(cx - 9 * k, high and blue or off)
    low_beam(cx + 22 * k, auto and green or off)
    leonida.text(cx + 39 * k, ty - 4 * k, "A", { size = 7 * k, color = auto and green or off })
    leonida.text(cx + 60 * k, ty - 2 * k, "►", { size = 13 * k, color = (real.right and blink) and green or off })
  end

  -- The RPM bar: segments lit up to the revs, the redline zone always tinted.
  local bx, by, bw, bh = x + 18 * s, y + h - 36 * s, w - 36 * s, 12 * s
  local n = 32
  local gap = 2.5 * s
  local seg_w = (bw - gap * (n - 1)) / n
  local lit = rpm / TOP_RPM * n
  for i = 0, n - 1 do
    local sx = bx + i * (seg_w + gap)
    local seg_rpm = (i + 0.5) / n * TOP_RPM
    local off = seg_rpm >= REDLINE and rgba(0x4a, 0x1c, 0x22, 255) or rgba(0x24, 0x28, 0x38, 255)
    if i + 1 <= lit then
      leonida.rect(sx, by, seg_w, bh, rpm_colour(seg_rpm, 255))
    elseif i < lit then
      leonida.rect(sx, by, seg_w, bh, off)
      leonida.rect(sx, by, seg_w * (lit - i), bh, rpm_colour(seg_rpm, 255))
    else
      leonida.rect(sx, by, seg_w, bh, off)
    end
  end
  for k = 0, TOP_RPM // 1000 do
    local mx = bx + bw * (k * 1000 / TOP_RPM)
    leonida.text(mx - 3 * s, by + bh + 2 * s, tostring(k), { size = 10 * s, color = k * 1000 >= REDLINE and redtext or dim })
  end
end

leonida.on("frame", function()
  local now = leonida.time()
  answers()
  if not settings.on and alpha <= 0 then return end  -- off: the title is asked nothing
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
  local in_vehicle = settings.on and vehicle ~= nil
  alpha = math.max(0, math.min(1, alpha + (in_vehicle and FADE or -FADE) * dt))
  if alpha > 0.01 then dash() end
end)

local page = leonida.menu.page("Speedometer")
page:toggle("Speedometer", settings.on, function(value) set("on", value) end,
  "A dash with the speed, the gear and the revs, shown only while you are in a vehicle.")
if page.choice then
  page:choice("Unit", { "km/h", "mph" }, settings.mph and 2 or 1, function(i) set("mph", i == 2) end,
    "Kilometres or miles an hour.")
  page:choice("Position", PLACES, settings.place, function(i) set("place", i) end,
    "Where the dash sits on the screen.")
end
if page.number then
  page:number("Size", settings.scale, { min = 0.6, max = 1.6, step = 0.1, decimals = 1, suffix = "x" },
    function(value) set("scale", value) end, "How big the dash is.")
end

say("loaded: shown in a vehicle; F4, Vehicles, Speedometer")
