// For a test alone (render/shorter/alike.rs): the first stage in front of a pixel program of the game that is looked at by itself. Each instance is
// one of sixteen strips of the picture from left to right; what it hands on goes by the corner, and the instance's number.
struct Corner {
    float4 position : SV_Position;
    float4 along : TEXCOORD1;
    nointerpolation uint strip : TEXCOORD2;
};

Corner corner(uint id : SV_VertexID, uint strip : SV_InstanceID) {
    float2 at = float2(id & 1, id >> 1);
    Corner c;
    c.position = float4(at.x * 2 - 1, 1 - 2 * (strip + at.y) / 16, 0.5, 1);
    c.along = float4(at * 2 - 1, at.x - at.y, 1);
    c.strip = strip;
    return c;
}

// The same strips with what the game's surfaces are handed (`front surface` in a recipe): two pairs of coordinates that go over their textures from slowly to fast and
// aslant, and everything else another value from corner to corner. (In the order of the pixel programs' own list, which gives each its register.)
struct Surface {
    float4 position : SV_Position;
    float4 color : COLOR0;
    float4 mask : COLOR1;
    float4 tint : COLOR2;
    float4 uv : TEXCOORD0;
    float3 detail : TEXCOORD1;
    float scale : TEXCOORD9;
    float3 eye : TEXCOORD3;
    float fade : TEXCOORD10;
    float3 normal : TEXCOORD4;
    float3 tangent : TEXCOORD5;
    float3 bitangent : TEXCOORD6;
    float3 tangent1 : TEXCOORD7;
    float3 bitangent1 : TEXCOORD8;
    float4 before : TEXCOORD19;
};

Surface surface(uint id : SV_VertexID, uint strip : SV_InstanceID) {
    const float2 at = float2(id & 1, id >> 1);
    const float fast = 0.4 * exp2(strip % 8 * 0.75), turned = 0.2 + 0.35 * strip;
    const float2 along = float2(at.x * cos(turned) - at.y * sin(turned) / 16, at.x * sin(turned) + at.y * cos(turned) / 16) * fast + 0.37 * strip;
    Surface s;
    s.position = float4(at.x * 2 - 1, 1 - 2 * (strip + at.y) / 16, 0.5, 1);
    s.color = float4(0.3 + 0.6 * at.x, 0.9 - 0.4 * at.y, 0.5, 0.8);
    s.mask = float4(1.4 * at.x, 0.6 * at.y, 0.4, 1);
    s.tint = float4(0.8 - 0.5 * at.x, 0.4, 0.2 + 0.7 * at.y, 1);
    s.uv = float4(along, along.yx * float2(1.3, -0.8) + 0.21);
    s.detail = float3(at, 0.5);
    s.scale = 0.8 + 0.6 * at.x + 0.3 * at.y;
    s.eye = float3(at.x * 2 - 1, at.y - 0.5, 1.5);
    s.fade = 0.3 + 0.5 * at.x;
    s.normal = float3(0.2 * at.x, 0.1 - 0.3 * at.y, 1);
    s.tangent = float3(1, 0.1 * at.y, -0.2 * at.x);
    s.bitangent = float3(-0.1 * at.x, 1, 0.3 * at.y);
    s.tangent1 = float3(0.9, 0.3 - 0.2 * at.x, 0.1);
    s.bitangent1 = float3(-0.3, 0.9, 0.2 * at.x);
    s.before = float4(at.x * 250 + 3, (strip + at.y) * 16 - 2, 0.5, 1 + 0.1 * at.x);
    return s;
}

// The same strips with what the game's foliage is handed (`front leaves`).
struct Leaves {
    float4 position : SV_Position;
    float4 uv : TEXCOORD0;
    float3 normal : TEXCOORD1;
    float opacity : COLOR3;
    float3 surface : TEXCOORD11;
    float3 tangent : TEXCOORD2;
    float3 bitangent : TEXCOORD3;
    float3 view : TEXCOORD4;
    nointerpolation uint flags : TEXCOORD5;
    float4 tint : COLOR1;
    float4 previous : TEXCOORD6;
};

Leaves leaves(uint id : SV_VertexID, uint strip : SV_InstanceID) {
    const float2 at = float2(id & 1, id >> 1);
    const float turned = 0.2 + 0.35 * strip, fast = 0.4 * exp2(strip % 8 * 0.75);
    Leaves s;
    s.position = float4(at.x * 2 - 1, 1 - 2 * (strip + at.y) / 16, 0.5, 1 + 0.5 * at.x);
    s.position.xyz *= s.position.w;
    s.uv = float4(float2(at.x * cos(turned) - at.y * sin(turned) / 16, at.x * sin(turned) + at.y * cos(turned) / 16) * fast + 0.37 * strip, at.yx);
    s.normal = float3(0.2 * at.x, 0.1 - 0.3 * at.y, 1);
    s.opacity = 0.7 + 0.3 * at.x;
    // (The face the edge test looks at: from square on to nearly edge on, over the strips.)
    s.surface = float3(at.x * 2 - 1, (at.y - 0.5) * 0.5, 1.5 + (at.x - 0.5) * 0.5 * strip);
    s.tangent = float3(1, 0.1 * at.y, -0.2 * at.x);
    s.bitangent = float3(-0.1 * at.x, 1, 0.3 * at.y);
    // (Through the volumes of the recipe and out on both sides: x from -3 to 3, y and z another for each strip.)
    s.view = float3(at.x * 6 - 3, (strip % 4 - 1.5) * 0.9 + 0.3 * at.y, (strip / 4 - 1.5) * 0.9 + 0.2 * at.x);
    s.flags = 0;
    s.tint = float4(0.8 - 0.5 * at.x, 0.4, 0.2 + 0.7 * at.y, 1);
    s.previous = float4(at.x * 250 + 3, (strip + at.y) * 16 - 2, 0.5, 1 + 0.1 * at.x);
    return s;
}


// The same strips with what a surface of one coat is handed that volumes can take away (`front coat`).
struct Coat {
    float4 position : SV_Position;
    float4 color : COLOR1;
    float2 uv : TEXCOORD0;
    float scale : TEXCOORD9;
    float3 normal : TEXCOORD1;
    float4 tangent : TEXCOORD4;
    float3 view : TEXCOORD3;
    float4 tint : COLOR2;
    float4 previous : TEXCOORD10;
    nointerpolation float4 opacity : TEXCOORD17;
};

Coat coat(uint id : SV_VertexID, uint strip : SV_InstanceID) {
    const float2 at = float2(id & 1, id >> 1);
    const float turned = 0.2 + 0.35 * strip, fast = 0.4 * exp2(strip % 8 * 0.75);
    Coat s;
    s.position = float4(at.x * 2 - 1, 1 - 2 * (strip + at.y) / 16, 0.5, 1 + 0.5 * at.x);
    s.position.xyz *= s.position.w;
    s.color = float4(0.3 + 0.6 * at.x, 0.9 - 0.4 * at.y, 0.5, 0.8);
    s.uv = float2(at.x * cos(turned) - at.y * sin(turned) / 16, at.x * sin(turned) + at.y * cos(turned) / 16) * fast + 0.37 * strip;
    s.scale = 0.8 + 0.6 * at.x + 0.3 * at.y;
    s.normal = float3(0.2 * at.x, 0.1 - 0.3 * at.y, 1);
    s.tangent = float4(1, 0.1 * at.y, -0.2 * at.x, strip & 1 ? 1 : -1);
    // (Through the volumes of the recipe and out on both sides, as `leaves`.)
    s.view = float3(at.x * 6 - 3, (strip % 4 - 1.5) * 0.9 + 0.3 * at.y, (strip / 4 - 1.5) * 0.9 + 0.2 * at.x);
    s.tint = float4(0.8 - 0.5 * at.x, 0.4, 0.2 + 0.7 * at.y, 1);
    s.previous = float4(at.x * 250 + 3, (strip + at.y) * 16 - 2, 0.5, 1 + 0.1 * at.x);
    // (Most of a game's surfaces are there altogether; every fourth strip here is on its way out.)
    s.opacity = strip % 4 == 3 ? 0.2 + 0.05 * strip : 1;
    return s;
}

// The same strips with what a far object's pictures of itself are handed (`front far`): another object for each strip, seen from one side, from two or from three.
struct Far {
    float4 position : SV_Position;
    float4 previous : TEXCOORD1;
    float4 tint : COLOR1;
    float4 place : TEXCOORD2;
    float4 side0 : TEXCOORD3;
    float4 side1 : TEXCOORD4;
    float4 side2 : TEXCOORD5;
    float3 stand : TEXCOORD6;
    nointerpolation float4 share : TEXCOORD7;
    nointerpolation uint3 tile : TEXCOORD8;
    nointerpolation float4 number : TEXCOORD9;
};

Far far(uint id : SV_VertexID, uint strip : SV_InstanceID) {
    const float2 at = float2(id & 1, id >> 1);
    const float3 shares[4] = { float3(1, 0, 0), float3(0.6, 0.4, 0), float3(0.5, 0.3, 0.2), float3(0.35, 0, 0.65) };
    Far s;
    s.position = float4(at.x * 2 - 1, 1 - 2 * (strip + at.y) / 16, 0.35 + 0.6 * at.x, 1 + 0.5 * at.x);
    s.position.xyz *= s.position.w;
    s.previous = float4(at.x * 250 + 3, (strip + at.y) * 16 - 2, 0.5, 1 + 0.1 * at.x);
    // (Every fourth object is on its way out.)
    s.tint = float4(0.8 - 0.5 * at.x, 0.4, 0.2 + 0.7 * at.y, strip % 4 == 2 ? 0.5 : 0);
    s.place = float4(0.2 + 1.6 * at.x, strip * 1.3 - 4, at * 0.7 + 0.1 * strip);
    // (A little past each picture's edge, as the title's are.)
    const float2 uv = float2(at.x, at.y) * 1.1 - 0.05;
    s.side0 = float4(uv, uv + float2(0.08, -0.05));
    s.side1 = float4(uv.yx, uv.yx + float2(-0.06, 0.07));
    s.side2 = float4(1 - uv, 1 - uv + float2(0.05, 0.05));
    s.stand = float3(0.1, -0.2, 0.15) * (1 + at.x);
    s.share = float4(shares[strip % 4], 0.4);
    s.tile = uint3(strip * 5, strip * 11 + 3, strip * 7 + 20) % 64;
    s.number = strip;
    return s;
}
