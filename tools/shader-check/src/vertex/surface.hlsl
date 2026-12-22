// The inputs of d9fcb8a4425fc59b.
struct Out {
    linear float clip0 : SV_ClipDistance0;
    noperspective float4 pos : SV_Position;
    nointerpolation uint4 t0 : TEXCOORD0;
    linear float4 t1 : TEXCOORD1;
    linear float4 t2 : TEXCOORD2;
    linear float2 t4 : TEXCOORD4;
    linear float2 t5 : TEXCOORD5;
    linear float3 t6 : TEXCOORD6;
    linear float t7 : TEXCOORD7;
};
Out main(uint id : SV_VertexID) {
    Out o;
    o.pos = float4(id & 1 ? 3 : -1, id & 2 ? 3 : -1, 0, 1);
    o.clip0 = 1;
    o.t0 = id;
    o.t1 = o.t2 = o.pos;
    o.t4 = o.t5 = o.pos.xy;
    o.t6 = o.pos.xyz;
    o.t7 = 1;
    return o;
}
