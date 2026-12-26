// fgcar.hlsl - the frame's depth and motion vectors as a frame generator that goes by them needs them around the car
// the player drives (crate::fgcar, which says why). How the car is known (the stencil's values, where the chase camera
// holds it, the numbers) and what its shadow needs are adapted from a GPL-3.0-or-later port (docs/credits.md); the
// passes are this layer's own. One source, compiled once per pass with PASS defined.
//
// Convention: m(p), a motion vector in render pixels, points from the current frame to the one before it. FSR shows a
// surface at p + m(p) / 2 in the frame it generates, and takes what is at q there from q + m / 2 in the frame before and
// from q - m / 2 in the current one.
//
// Passes: 0 START (one group), 1 FIND (the car's nearest body pixel; the picture's brightness), 2 GATHER (its box, how it
// moves), 3 SETTLE (one group: the road's motion under it), 4 CAR (its pixels), 5 STAY (what stays on the screen with
// it), 6 GIVE (the depth and vectors handed over).

cbuffer Settings : register(b0)
{
    uint2 Size;          // the render size
    float2 MotionScale;  // the title's vectors to render pixels
    uint DepthInverted;  // 1: depth 1 is near
    uint BeforeValid;    // 0: no brightness of the frame before (a reset)
    uint PictureLinear;  // 1: the picture is linear light, not encoded for a screen
    float Zoom;          // how much larger the current frame shows what stays before the camera (field of view)
    float2 PictureAt;    // where the picture begins in its texture (0: at its corner), and how much of it it takes
    float2 PicturePart;
    float RoadLeastPx;   // the least the road moves under the car, in render pixels, for there to be anything to do
    uint Whole;          // 1: the whole of a shade stays with its edge, and what the generator would find no sample for
};

Texture2D<uint2> Stencil : register(t0);
Texture2D<float2> Motion : register(t1);
Texture2D<float> Depth : register(t2);
Texture2D<float4> Picture : register(t3);
Texture2D<float> LightBefore : register(t4);
RWTexture2D<float> GivenDepth : register(u0);
RWTexture2D<float2> GivenMotion : register(u1);
RWTexture2D<float> Light : register(u2);
RWTexture2D<uint> Mark : register(u3);   // 0 the world, 1 the car, 2 what stays with it and hides the road, 3 what stays
RWTexture2D<uint> Car : register(u4);    // one row of figures, below
SamplerState Linear : register(s0);

// Car's figures.
#define NEAREST 0u       // the candidate nearest Anchor, packed, complemented (0: none)
#define BOX 1u           // the box: least x and y, most x and y
#define COUNT 5u         // the body's pixels, and the sum of how each moves beside the zoom
#define SUM_X 6u
#define SUM_Y 7u
#define ROAD 8u          // the road's motion under the car, render pixels (0: nothing to do)
#define STILL_X 9u       // how the car moves beside the zoom
#define STILL_Y 10u
#define NEARER 11u       // how much nearer the car is said to be
#define FIGURES 12u

// The title's stencil: a bit of all a vehicle is made of, and the value of its body.
static const uint VehicleBit = 0x40u;
static const uint BodyMask = 0x43u;
static const uint Body = 0x42u;

// Where the chase camera holds the car, in parts of the picture, and how far from there its body is looked for, in parts
// of its height.
static const float2 Anchor = float2(0.5f, 0.75f);
static const float AnchorReach = 0.15f;
// The most the car moves on the screen between two frames, in render pixels.
static const float StillPx = 4.0f;
// Body pixels within this ratio of the nearest one's distance are the same car's; its other parts within the wider one.
static const float BodyRatio = 1.25f;
static const float CarRatio = 2.2f;
// What under the car moves at most this share of the road's motion moves with the car.
static const float UnderShare = 0.2f;
// Under the body: this share of the picture's height, and half the road's motion, at most the second share.
static const float BelowShare = 0.025f;
static const float BelowMost = 0.12f;
// What falls on the road near the car: the box grown by these shares of its width and its height.
static const float ZoneSides = 0.8f;
static const float ZoneAbove = 0.3f;
static const float ZoneBelow = 1.0f;
// The least the car is said to be nearer, and the most.
static const float NearerLeast = 1.25f;
static const float NearerMost = 2.5f;
// Enough to keep its place from the road's, and too little for the generator to refuse the road behind it.
static const float NearerBarely = 1.03f;
// Two brightnesses are apart from this share of the brighter one.
static const float Apart = 0.2f;
// Of that difference, what two brightnesses that are the same may differ by.
static const float SameShare = 0.3f;
// And what belongs to neither side of an edge is further than this share from both.
static const float EdgeShare = 0.15f;
// The least they are apart where one sample is all there is.
static const float ApartOneSide = 0.03f;
// Two brightnesses within this ratio are in the same shade.
static const float ShadeRatio = 1.5f;
// A sum's unit, in parts of a pixel.
static const float SumUnit = 64.0f;

bool Inside(int2 p) { return all(p >= 0) && all(p < int2(Size)); }
int2 Held(int2 p) { return clamp(p, int2(0, 0), int2(Size) - 1); }
uint StencilAt(int2 p) { return Stencil.Load(int3(p, 0)).g; }
bool IsVehicle(int2 p) { return (StencilAt(p) & VehicleBit) != 0u; }
bool IsBody(int2 p) { return (StencilAt(p) & BodyMask) == Body; }
float2 MotionAt(int2 p) { return Motion.Load(int3(p, 0)) * MotionScale; }
// In proportion to 1 / distance whichever way the depth goes: used in ratios.
float NearnessOf(float depth) { return max(DepthInverted != 0u ? depth : 1.0f - depth, 1e-12f); }
float NearnessAt(int2 p) { return NearnessOf(Depth.Load(int3(p, 0))); }
bool Within(float a, float b, float ratio) { return max(a, b) <= min(a, b) * ratio; }

// The motion of what stays before the camera at p while the field of view changes.
float2 ZoomMotion(int2 p) { return (float2(p) + 0.5f - 0.5f * float2(Size)) * (1.0f / Zoom - 1.0f); }
bool IsStill(int2 p) { return length(MotionAt(p) - ZoomMotion(p)) <= StillPx; }

float FromAnchor(uint2 p) { return length(float2(p) + 0.5f - Anchor * float2(Size)); }
bool Candidate(uint2 p) { return FromAnchor(p) <= AnchorReach * float(Size.y) && IsBody(int2(p)) && IsStill(int2(p)); }

uint Figure(uint i) { return Car[uint2(i, 0u)]; }
uint4 BoxOf() { return uint4(Figure(BOX), Figure(BOX + 1u), Figure(BOX + 2u), Figure(BOX + 3u)); }
bool NoBox(uint4 box) { return box.x > box.z || box.y > box.w; }
// How the car moves at p: what stays on the screen with it moves so too.
float2 StillMotion(int2 p) { return ZoomMotion(p) + float2(asfloat(Figure(STILL_X)), asfloat(Figure(STILL_Y))); }
int BelowPx(float road) { return int(min(BelowShare * float(Size.y) + 0.5f * road, BelowMost * float(Size.y)) + 0.5f); }

// How much p is in the zone of what falls on the road: 1 near the box, 0 at the zone's edge.
float ZoneWeight(int2 p, int4 box)
{
    const float2 size = float2(box.zw - box.xy) + 1.0f;
    const float2 at = float2(p) + 0.5f;
    const float2 lead = max(float2(box.xy) - at, 0.0f) / (size * float2(ZoneSides, ZoneAbove));
    const float2 trail = max(at - float2(box.zw) - 1.0f, 0.0f) / (size * float2(ZoneSides, ZoneBelow));
    const float past = max(max(lead.x, lead.y), max(trail.x, trail.y));
    return saturate(2.0f * (1.0f - past));
}

#if PASS == 0

[numthreads(FIGURES, 1, 1)]
void main(uint i : SV_GroupIndex)
{
    Car[uint2(i, 0u)] = (i == BOX || i == BOX + 1u) ? 0xffffffffu : 0u;
}

#elif PASS == 1

groupshared uint GroupNearest;

[numthreads(8, 8, 1)]
void main(uint2 p : SV_DispatchThreadID, uint t : SV_GroupIndex)
{
    if (t == 0u)
        GroupNearest = 0u;
    GroupMemoryBarrierWithGroupSync();
    if (all(p < Size))
    {
        const float2 at = PictureAt + (float2(p) + 0.5f) / float2(Size) * PicturePart;
        float3 colour = max(Picture.SampleLevel(Linear, at, 0.0f).rgb, 0.0f);
        float light = (colour.r + colour.g + colour.b) / 3.0f;
        Light[p] = PictureLinear != 0u ? pow(light, 1.0f / 2.2f) : light;
        if (Candidate(p))
        {
            // The distance from Anchor in the high 12 bits, the nearness in the low 20.
            const uint away = min(uint(round(FromAnchor(p))), 4095u);
            uint ignored;
            InterlockedMax(GroupNearest, ~((away << 20) | (asuint(NearnessAt(int2(p))) >> 11)), ignored);
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if (t == 0u && GroupNearest != 0u)
    {
        uint ignored;
        InterlockedMax(Car[uint2(NEAREST, 0u)], GroupNearest, ignored);
    }
}

#elif PASS == 2

groupshared uint GroupBox[4];
groupshared int GroupSum[3];

float SeedNearness() { return asfloat((~Figure(NEAREST) & 0xfffffu) << 11); }

[numthreads(8, 8, 1)]
void main(uint2 p : SV_DispatchThreadID, uint t : SV_GroupIndex)
{
    if (t == 0u)
    {
        GroupBox[0] = 0xffffffffu;
        GroupBox[1] = 0xffffffffu;
        GroupBox[2] = 0u;
        GroupBox[3] = 0u;
        GroupSum[0] = 0;
        GroupSum[1] = 0;
        GroupSum[2] = 0;
    }
    GroupMemoryBarrierWithGroupSync();
    if (Figure(NEAREST) != 0u && all(p < Size) && IsBody(int2(p)) && IsStill(int2(p))
        && Within(NearnessAt(int2(p)), SeedNearness(), BodyRatio))
    {
        uint ignored;
        InterlockedMin(GroupBox[0], p.x, ignored);
        InterlockedMin(GroupBox[1], p.y, ignored);
        InterlockedMax(GroupBox[2], p.x, ignored);
        InterlockedMax(GroupBox[3], p.y, ignored);
        const int2 moves = int2(round((MotionAt(int2(p)) - ZoomMotion(int2(p))) * SumUnit));
        int no;
        InterlockedAdd(GroupSum[0], 1, no);
        InterlockedAdd(GroupSum[1], moves.x, no);
        InterlockedAdd(GroupSum[2], moves.y, no);
    }
    GroupMemoryBarrierWithGroupSync();
    if (t == 0u && GroupSum[0] != 0)
    {
        uint ignored;
        InterlockedMin(Car[uint2(BOX, 0u)], GroupBox[0], ignored);
        InterlockedMin(Car[uint2(BOX + 1u, 0u)], GroupBox[1], ignored);
        InterlockedMax(Car[uint2(BOX + 2u, 0u)], GroupBox[2], ignored);
        InterlockedMax(Car[uint2(BOX + 3u, 0u)], GroupBox[3], ignored);
        InterlockedAdd(Car[uint2(COUNT, 0u)], uint(GroupSum[0]), ignored);
        InterlockedAdd(Car[uint2(SUM_X, 0u)], uint(GroupSum[1]), ignored);
        InterlockedAdd(Car[uint2(SUM_Y, 0u)], uint(GroupSum[2]), ignored);
    }
}

#elif PASS == 3

[numthreads(1, 1, 1)]
void main()
{
    const uint4 box = BoxOf();
    if (NoBox(box))
        return;
    const float count = max(float(Figure(COUNT)), 1.0f);
    Car[uint2(STILL_X, 0u)] = asuint(float(int(Figure(SUM_X))) / (SumUnit * count));
    Car[uint2(STILL_Y, 0u)] = asuint(float(int(Figure(SUM_Y))) / (SumUnit * count));
    // The road just under the body, at a quarter, half and three quarters of its width: the most of the three, for one
    // may fall on what the car carries.
    const int under = min(int(box.w) + int(BelowShare * float(Size.y)) + 2, int(Size.y) - 1);
    float road = 0.0f;
    float roadNearness = 0.0f;
    [unroll]
    for (int i = 1; i <= 3; ++i)
    {
        const int2 p = int2(int(box.x) + int(box.z - box.x) * i / 4, under);
        const float2 m = MotionAt(p);
        if (length(m) > road && !IsVehicle(p))
        {
            road = length(m);
            // As near as what the generator brings from there onto the car's lowest rows.
            roadNearness = max(NearnessAt(p), NearnessAt(Held(int2(round(float2(p) - 0.5f * m)))));
        }
    }
    if (road < RoadLeastPx)
        return;
    Car[uint2(ROAD, 0u)] = asuint(road);
    const float car = asfloat((~Figure(NEAREST) & 0xfffffu) << 11);
    Car[uint2(NEARER, 0u)] = asuint(clamp(NearerLeast * roadNearness / car, NearerLeast, NearerMost));
}

#elif PASS == 4

[numthreads(8, 8, 1)]
void main(uint2 at : SV_DispatchThreadID)
{
    if (any(at >= Size))
        return;
    const int2 p = int2(at);
    uint mark = 0u;
    const float road = asfloat(Figure(ROAD));
    if (road > 0.0f)
    {
        const int4 box = int4(BoxOf());
        const int2 grow = (box.zw - box.xy) / 8 + 2;
        const int below = BelowPx(road);
        if (p.x >= box.x - grow.x && p.x <= box.z + grow.x && p.y >= box.y - grow.y && p.y <= box.w + max(grow.y, below))
        {
            const float car = asfloat((~Figure(NEAREST) & 0xfffffu) << 11);
            if (IsVehicle(p))
                mark = Within(NearnessAt(p), car, CarRatio) ? 1u : 0u;
            // What the stencil leaves out under the body (its underside, exhausts, a hitch) and the title moves with it.
            else if (p.x >= box.x && p.x <= box.z && p.y >= (box.y + box.w) / 2 && p.y <= box.w + below
                && length(MotionAt(p) - StillMotion(p)) <= max(StillPx, UnderShare * road))
                mark = 1u;
        }
    }
    Mark[at] = mark;
}

#elif PASS == 5

// The least and the most brightness at p and beside it, in the frame before (its place 0) or in this one: what a sample
// a part of a pixel off can be.
float2 LightRange(int2 p, bool before)
{
    float2 range = float2(1e9f, -1e9f);
    [unroll]
    for (int i = 0; i < 9; ++i)
    {
        const int2 q = Held(p + int2(i % 3, i / 3) - 1);
        const float light = before ? LightBefore.Load(int3(q, 0)) : Light[uint2(q)];
        range = float2(min(range.x, light), max(range.y, light));
    }
    return range;
}

// How far apart two ranges are; 0 where they meet.
float Gap(float2 a, float2 b) { return max(max(a.x - b.y, b.x - a.y), 0.0f); }

int2 PixelAt(float2 at) { return int2(floor(at)); }
bool IsCar(int2 p) { return Mark[uint2(Held(p))] == 1u; }

// The car's shadow and its lights stay with the car on the screen while the road they fall on moves: of what is at p in
// the generated frame, the two real frames' samples along the road's vector are then on either side of an edge that has
// not moved, and p is on one of them. What is on the edge's darker side stays, and is nearer; what is on the other side
// then finds its sample across the edge refused, and is taken from its own side alone, moving as the road does. (An
// edge of the road's own, a painted line, moves with it: the light at the samples' places is not the same in both
// frames. A light that fades slowly is drawn right by the mean of the two samples.)
[numthreads(8, 8, 1)]
void main(uint2 at : SV_DispatchThreadID)
{
    if (any(at >= Size) || BeforeValid == 0u || Mark[at] != 0u || asfloat(Figure(ROAD)) <= 0.0f)
        return;
    const int2 p = int2(at);
    const float weight = ZoneWeight(p, int4(BoxOf()));
    if (weight <= 0.0f || IsVehicle(p))
        return;
    const float2 m = MotionAt(p);
    if (length(m) < StillPx)
        return;
    const float2 centre = float2(p) + 0.5f;
    const float2 still = StillMotion(p);
    const int2 before = PixelAt(centre + 0.5f * m);
    const int2 after = PixelAt(centre - 0.5f * m);
    // A side is of use where it is on the screen and not the car, which hid the road there (or a little further on: the
    // generator widens what is near).
    const float2 on = 2.0f * normalize(m);
    const bool useBefore = Inside(before) && !IsCar(before) && !IsCar(PixelAt(centre + 0.5f * m + on));
    const bool useAfter = Inside(after) && !IsCar(after) && !IsCar(PixelAt(centre - 0.5f * m - on));
    if (!useBefore && !useAfter)
        return;
    const float2 a = useBefore ? LightRange(before, true) : LightRange(p, false);
    const float2 b = useAfter ? LightRange(after, false) : LightRange(p, false);
    const float gap = Gap(a, b);
    const float brightest = max(max(a.y, b.y), 1e-3f);
    // (Not where the other sample is off the screen: what stays there would leave a hole a step further up.)
    const bool oneSide = useBefore != useAfter && Inside(before) && Inside(after);
    if (gap * weight <= (oneSide ? ApartOneSide : Apart) * brightest)
        return;
    const float same = SameShare * gap;
    // How much the light has changed at the samples' places between the two frames.
    const float changed = max(useBefore ? Gap(a, LightRange(PixelAt(float2(before) + 0.5f - still), false)) : 0.0f,
        useAfter ? Gap(b, LightRange(PixelAt(float2(after) + 0.5f + still), true)) : 0.0f);
    // Of an edge, the darker side. (An edge, not a slope: of the way between p and the sample on the bright side, what
    // is neither is a pixel and a half or a seventh.)
    const bool brightAfter = b.y > a.y;
    const float bright = brightAfter ? b.x : a.x;
    const float dark = brightAfter ? a.y : b.y;
    const float halfway = 0.5f * length(m);
    int between = 0;
    [unroll]
    for (int i = 1; i <= 8; ++i)
    {
        const int2 q = Held(PixelAt(centre + (brightAfter ? -0.5f : 0.5f) * float(i) / 9.0f * m));
        const float light = brightAfter ? Light[uint2(q)] : LightBefore.Load(int3(q, 0));
        between += (light > dark + EdgeShare * gap && light < bright - EdgeShare * gap) ? 1 : 0;
    }
    const float here = Light[at];
    const float was = LightBefore.Load(int3(Held(PixelAt(centre + still)), 0));
    const float loose = 0.5f * gap + 0.05f * brightest;
    const bool edge = float(between) / 8.0f * halfway <= max(1.5f, 0.15f * halfway);
    if (gap * weight > Apart * brightest && edge && changed <= same && max(here, was) <= dark + same)
        Mark[at] = 2u;
    // Where the car hides one sample, the other would be shown alone: right for the road, not for the light on it.
    else if (oneSide && max(abs(here - was), changed) <= loose)
        Mark[at] = 3u;
}

#elif PASS == 6

// Whether the generator refuses the sample at `centre` + `m`, or a little nearer or further (the vector it uses there is
// not quite p's): behind something nearer, or off the screen.
bool IsRefused(float2 centre, float2 m)
{
    bool refused = !Inside(int2(floor(centre + m)));
    [unroll]
    for (int i = 0; i < 4; ++i)
    {
        const int2 q = int2(floor(centre + m * (0.8f + 0.2f * float(i))));
        refused = refused || (Inside(q) && (Mark[uint2(q)] == 1u || Mark[uint2(q)] == 2u));
    }
    return refused;
}

// Whether p is in the shade of what stays: what the generator shows at p comes from p - m / 2, and where that stays, or
// lies in the same shade before what stays, nothing comes to p. So the whole of the shade stays, as far as Steps go.
static const int Steps = 8;

bool InItsShade(float2 centre, float2 m)
{
    const float here = Light[uint2(int2(centre))];
    [loop]
    for (int i = 1; i <= Steps; ++i)
    {
        const int2 q = int2(floor(centre - 0.3f * m * float(i)));
        if (!Inside(q))
            return false;
        const uint mark = Mark[uint2(q)];
        const float light = Light[uint2(q)];
        if (mark == 1u || max(light, here) > min(light, here) * ShadeRatio + 0.01f)
            return false;
        if (mark == 2u)
            return true;
    }
    return false;
}

[numthreads(8, 8, 1)]
void main(uint2 at : SV_DispatchThreadID)
{
    if (any(at >= Size))
        return;
    const int2 p = int2(at);
    float depth = Depth.Load(int3(p, 0));
    float2 given = Motion.Load(int3(p, 0));
    uint mark = 0u;
    if (asfloat(Figure(ROAD)) > 0.0f)
    {
        const float2 m = given * MotionScale;
        const float2 centre = float2(p) + 0.5f;
        mark = Mark[at];
        // Both samples would be refused: the generator would then make this up.
        if (Whole != 0u && mark == 0u && length(m) >= StillPx && ZoneWeight(p, int4(BoxOf())) > 0.0f && !IsVehicle(p)
            && (InItsShade(centre, m) || (IsRefused(centre, 0.5f * m) && IsRefused(centre, -0.5f * m))))
            mark = 2u;
        if (mark != 0u)
        {
            float nearness = NearnessOf(depth);
            if (mark != 1u)
            {
                // Nearer than the road the generator brings here, which is nearer the camera now.
                nearness = max(nearness, NearnessAt(Held(int2(floor(centre - 0.5f * m)))));
                given = StillMotion(p) / MotionScale;
            }
            nearness = min(nearness * (mark == 1u ? asfloat(Figure(NEARER)) : (mark == 2u ? NearerLeast : NearerBarely)), 1.0f);
            depth = DepthInverted != 0u ? nearness : 1.0f - nearness;
        }
    }
    GivenDepth[at] = depth;
    GivenMotion[at] = given;
}

#endif
