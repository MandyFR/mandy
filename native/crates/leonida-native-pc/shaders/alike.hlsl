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
