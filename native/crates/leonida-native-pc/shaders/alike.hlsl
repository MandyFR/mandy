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
