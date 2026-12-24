// The inputs of 6318f669e4f17d65 and 7c649c422f6208e4.
struct Out {
    noperspective float4 pos : SV_Position;
    float4 t0 : TEXCOORD0;
    float4 t1 : TEXCOORD1;
};
Out main(uint id : SV_VertexID) {
    Out o;
    o.pos = float4(id & 1 ? 3 : -1, id & 2 ? 3 : -1, 0, 1);
    o.t0 = o.pos;
    o.t1 = o.pos;
    return o;
}
