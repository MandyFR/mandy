// The inputs of c3f65a5eb6b8cbb3.
struct Out {
    noperspective float4 pos : SV_Position;
    nointerpolation uint t3 : TEXCOORD3;
};
Out main(uint id : SV_VertexID, uint instance : SV_InstanceID) {
    Out o;
    o.pos = float4(id & 1 ? 3 : -1, id & 2 ? 3 : -1, 0, 1);
    o.t3 = instance;
    return o;
}
