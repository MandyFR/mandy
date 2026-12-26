// The entries of `by_hash::IDLE_LDS_READS`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
&[
    // - CS_ScanMip0-3: the lanes with an odd x or y at the reads of the 2 x 2 reduction
    //   (0x3d4-0x43c in ScanMip0, 0x338-0x398 in ScanMip1-3; the addresses are made under the
    //   same mask: v19 at 0x424 of ScanMip0 still holds a gathered texel in the other lanes),
    //   three of four lanes at the second reduction (0x510-0x550 / 0x464-0x4ac), and every
    //   lane but thread 0 at 0x5dc / 0x534.
    // - CS_TemporalResolve2_Opaque_FrameStatistics: the lanes without work (s6 at 0x520) at the
    //   reads of the 8 x 8 cache (0x67c-0xb5c), and every lane but thread 0 at 0x1fc0.
    // - CS_GenerateShadowMasks_HairOnly: the read at 0x7ad8, which the wave-wide branches keep
    //   under EXEC as a guard; CS_GenerateShadowMasks / _Raytraced: the same read at 0x7aa8 /
    //   0x7a18.
    // - CS_Tiling_Generate_Opaque: in the class loop the read of LDS[0] at 0x49c by the lanes
    //   that are not in it (their address register holds a gathered value's bits), and every
    //   lane but thread 0 at the read at 0x758 behind it.
    0x3c196d81eca7ff15, // CS_ScanMip0
    0xacf14a70f37fb012, // CS_ScanMip1
    0xf79824724d8e2daf, // CS_ScanMip2
    0xf0aa2b1e79275592, // CS_ScanMip3
    0x71883e40620a567a, // CS_TemporalResolve2_Opaque_FrameStatistics
    0x0a5ecfee6b79e13b, // CS_GenerateShadowMasks_HairOnly
    0xbc76c37f9fa3672b, // CS_GenerateShadowMasks
    0x12b0005a30bc18a9, // CS_GenerateShadowMasks_Raytraced
    0x2cc4c197ee29e291, // CS_Tiling_Generate_Opaque
    // - CS_TraceShadowRays_ScreenSpaceOnlyFullRes (whole.rs, WaveWide): the read of LDS[0] at
    //   0x6324, whose address v1 is set to 0 at 0x631c under the EXEC of 0x6318 only.
    0xeb9a057a81d18c42, // CS_TraceShadowRays_ScreenSpaceOnlyFullRes
    // - CS_DensityShadowMapMips: three reductions through LDS, each under an EXEC that a
    //   `v_cmpx_eq_u32` on the lane's coordinate bits narrows in front of an `s_cbranch_execz`
    //   the translation leaves out (0xf4 / 0xf8 with the reads 0x11c-0x188, 0x1e4 / 0x1e8 with
    //   0x22c-0x254, 0x2cc / 0x2d0 with 0x318-0x348); the address registers are made under the
    //   same mask, and a lane outside it holds a float's bits there: an NVIDIA card with its
    //   shader error reporting on stops the program at such a read ("Out-Of-Range Address").
    0x5b2ce592c3a5dd09, // CS_DensityShadowMapMips
    // - CS_TV_Tiled and TV_Tiled_LocalLights: the read of the tile's max and min words (LDS[0]
    //   and LDS[1], 0x4c4 / 0x4e4) by the lanes that `v_cmpx_eq_u32 exec, 0, v14` and the
    //   `s_andn2_b64` after it (0x454-0x470 / 0x468-0x490) take out of EXEC: v22, the address
    //   register, is set to 0 under that EXEC (0x4ac / 0x4d4), and a lane outside it still holds
    //   a gathered texel's bits there (`image_gather4_lz v[20:23]`, 0xe8 / 0xf8).
    0x5dc3b25986622949, // CS_TV_Tiled
    0x6f225b641c5b0708, // TV_Tiled_LocalLights
    // The other programs that read LDS in a form with skips or early-outs left out and have no
    // replacement shader: the same holds for each (every `ds_read` behind a branch left out is
    // reached by the lanes the console kept from it), the places not listed one by one.
    0x03e3e26783a5799b, // CS_RayBudgeting_Cull_RayBinning
    0x119ee96f602f1668, // CS_MergeQuads
    0x55679a0547649d0b, // CS_Tree_BatchCull
    0x647443e8b7b68415, // CS_GeneratePowerOfTwoMips
    0x7168dd781ca7efb9, // CS_RayPrePass_Opaque_SSR
    0x78c04f8d197a2904, // CS_AmbientMapSkyClassified32
    0x7c4002c5baa28f33, // CS_GenerateNonPowerOfTwoAlongYMips
    0x89d08e561897d4e5, // CS_Tree_BatchCull_ImposterOnly
    0xd2b169b82f67ec5b, // CS_RayPrePass_Alpha
    0xdd411d22d78b3625, // CS_GenerateRayBins
    0xdf3cf10a274e26ca, // CS_Emit_Static_Cylinder
    0xe24dff38794241ab, // CS_AmbientMapSkyClassified16
    0xeae3498e6553afa8, // CS_CalcRasterClassificationListCounts
    0xe798cc38df9dabc0, // CS_LightMapPropagate
    0xf8f50ab85e7b10bb, // CS_DrawBatch
    // Reads seen out of the group's memory on a host (an LDS fault in an Aftermath capture),
    // each from lanes outside EXEC:
    // - CS_CullWaterPatchesUsingCalmingInfo, and the plane-shot program (a read past the
    //   group's 131 dwords).
    // - TemporalResolve1_Alpha: a read of the group's uint[385] followed by a select that keeps
    //   the value only in the lanes that run.
    // - CS_CalcRTClassificationListCounts: the same form on the group's uint[929], in two
    //   captures; its raster sibling eae3498e6553afa8 is above.
    0xcbf9b65f2249ba96, // CS_CullWaterPatchesUsingCalmingInfo
    0xbad01f53f53248e5, // plane-shot
    0x34992f2b65a789a5, // TemporalResolve1_Alpha
    0x67353810417f6c19, // CS_CalcRTClassificationListCounts
    // The entries below were found by going over every program's reads on a host of 32-lane waves:
    // each `ds_read` that lanes outside EXEC come to is followed back through what makes its address, and
    // the program is here where what such a lane then holds can lie past the group's memory. What they
    // read is dropped, so the picture is the same with the rule and without it. Not here, for each read
    // such a lane comes to is inside the memory (its own thread number, a field of eight bits or 0 makes
    // the address): 0x105a79dad3c5dfbf CS_AccelerationVolume, 0x2da4beb386509b77
    // CS_AlphTransmissionPrefilterMip, 0x38a65783327c30b6 CS_BiasedDotOperation, 0x3eed5349508763fb
    // CS_DotOperation, 0x5c6224a6bc3a4066 CS_AlphaTransmissionDepthTileGenerationMip1. Nor
    // 0x926c46bab3b86bd6 and 0x1f1fbd86759b3da2, which run as programs of ours.
    // - Sums, maxima and orders over the group, half the lanes at a time (32, 16, 8, 4, 2 of them, each
    //   round behind a `v_cmpx_gt_u32` on the thread's number and an `s_cbranch_execz`): the other lanes
    //   read at the same distance from a thread's number that no round has, up to twice the memory, and
    //   at the last read, thread 0's alone, their address register holds a sum's bits (it is set to 0
    //   under that EXEC only).
    0x24a83bd1f400880f, // CS_ReduceProductTechnique (9 reads, 0x1b0-0x310)
    0x95efe597345a9e17, // CS_ReduceSumTechnique (9 reads, 0x1a8-0x308)
    0xc41ee78453b1eed8, // CS_ReduceMeanTechnique (6 reads, 0x1a8-0x298)
    0xe52a6557e730c889, // CS_ReduceMaxTechnique (9 reads, 0x1ac-0x310)
    0xfcbb2e25040a325b, // CS_ReduceMinTechnique (9 reads, 0x1ac-0x310)
    0xe72489e94f2e167a, // CS_ReduceL2NormTechnique (9 reads, 0x1a0-0x310)
    0x6b1ec09dad51d662, // CS_ReduceStdTechnique (7 reads, 0x1a8-0x61c)
    0xe45172602f6280b6, // CS_ReduceVarianceTechnique (7 reads, 0x1a8-0x61c)
    0x3931481a3e2ff49f, // CS_ReduceArgMaxTechnique (15 reads, 0x26c-0xa5c)
    0x7031554d409c394f, // CS_ReduceArgMinTechnique (15 reads, 0x26c-0xa5c)
    // - The same rounds over the terms of a sky's or a probe's light, five or more registers of addresses to
    //   a round, most made under the round's EXEC: the lanes out of it hold colours or halves there.
    0x070a5e1b3f1bd670, // CS_AmbientMapSkyCB32 (44 reads, 0x81c-0x1964)
    0x407d9e8a4dae72e5, // CS_AmbientMapSkyClassified64 (39 reads, 0x840-0x1da4)
    0x9b0e0aa220136c9b, // CS_AmbientMapSkyCB16 (26 reads, 0x850-0x1564)
    0xdd4e462e22e17379, // CS_AmbientMapSky16 (26 reads, 0x840-0x154c)
    0xe328f21c870d6a84, // CS_AmbientMapSky32 (68 reads, 0x80c-0x1954)
    0xd2acc0bad48916d2, // CS_AmbientMapSkyLocal32 (68 reads, 0x838-0x1984)
    0x0a5d4f9047b3dce4, // CS_IrradianceCache_IntegrateIrradianceSH (36 reads, 0x1170-0x22cc)
    // - The reductions of a picture's blocks: `v_cmpx_eq_u32 exec, 0, v8` leaves one lane in four (thread
    //   number & 9), then one in sixteen (& 27); the others read at the same distance from their own
    //   number, past the memory at some of the reads, and at the last ones, thread 0's, v16 holds a colour
    //   (it is set to 0 under that EXEC only).
    0x1e39de85388c6540, // CS_GenerateNonPowerOfTwoAlongXMips (9 reads, 0x314-0x4f8)
    0xb208a056b297b48d, // CS_GenerateNonPowerOfTwoAlongXYMips (9 reads, 0x314-0x4f8)
    // - The shadow masks with the hair looked up in the picture: the read of LDS[0], whose address v24 is
    //   set to 0 one instruction before it under the same EXEC; a lane out of it still has a coordinate, or
    //   that coordinate plus 256. The read at 0x7ad8 of CS_GenerateShadowMasks_HairOnly above, elsewhere.
    0x2889c21328c69e58, // CS_GenerateShadowMasks_SampleHairScreenSpace (0x4f9c)
    0x888af37a584acf98, // CS_GenerateShadowMasksHairOnly_SampleHairScreenSpace (0x4fcc)
    // - The reflections' resolves over the frames: the cache of texels around the pixel, read at places
    //   made from the pixel's own coordinates under the EXEC of the pixels that have a reflection; the
    //   others hold a coordinate or a weight as a float. The last read of three of them, the group's word at
    //   LDS[0], is of the lanes one more `s_and_saveexec_b64` leaves, whose register is set to 0 behind it.
    0x0ffd3b911e35e7d0, // CS_TemporalResolve1_Opaque_FrameStatistics (13 reads, 0x5b4-0x1f9c)
    0x3c9d23fa83d63d43, // CS_TemporalResolveOpaque2 (11 reads, 0x3ac-0x1a4c)
    0x4031c6c05fa7ec48, // CS_TemporalResolveOpaque_FrameStatistics (35 reads, 0x3b0-0x20b4)
    0x6547aeeef562cc81, // CS_TemporalResolve1_Opaque (0x5a8, 0x5b0)
    0xcdaa46da629ca631, // CS_TemporalResolve1_Water (0x69c, 0x6a4)
    0x068786c4b7e04851, // CS_TemporalResolveAlpha (14 reads, 0x4cc-0x8a0)
    0x1069ceb574bc92ca, // CS_TemporalResolveAlpha (14 reads, 0x840-0xcc8)
    0x441c0b3940ddfa2d, // CS_TemporalResolveWater (14 reads, 0x700-0xb88)
    0x780546beec578f2c, // CS_TemporalResolveWater (14 reads, 0x3b4-0x788)
    // - The ray prepasses: the group's word at LDS[0], read at an address set to 0 under the EXEC of the
    //   lanes with a pixel; in the others the register holds what the code before it left there.
    0x11276d0c8bbe180a, // CS_RayPrePass_Water_SSR (0x18e8)
    0x049459e0c78e0d50, // CS_RayPrePass_Water (0xde0)
    0xedb8e66237fc38e6, // CS_RayPrePass_Alpha_SSR (0x18b0)
    0xfd8393c7f4e0e3da, // CS_RayPrePass_Opaque (0x2440)
    // - The screen probes: neighbours' probes and their distances, at addresses made under an EXEC that
    //   `v_cmpx_eq_u32 exec_lo, -1`, `v_cmpx_lg_f32` or the end of a loop (`s_andn2_b32`) narrows in front of
    //   the reads with no branch: all but the last program make such reads on a host of 64-lane waves too.
    0x3b4f6eb5edb79848, // CS_ScreenProbes_TemporalResolve_CB_ReflectiveCaustics (11 reads, 0x7e8-0xc54)
    0xcf76630573822d04, // CS_ScreenProbes_TemporalResolve_CB (11 reads, 0x7e8-0xc54)
    0x2bed88a03a2f5558, // CS_ScreenProbes_TemporalResolve_ReflectiveCaustics (0xc84, 0xc8c, 0xc94)
    0x5053352ac4370ca1, // CS_ScreenProbes_TemporalResolve (0xc74, 0xc7c, 0xc84)
    0x17e736204a05a105, // CS_ScreenProbes_PrefilterRadianceMips (4 reads, 0x1938-0x1b64)
    // - Reads in front of which the title's code narrows EXEC with no branch, so on every host: the
    //   shadow masks' smoothing (`v_cmpx_gt_u32 exec, 8, v20` and the `s_andn2_b64` that ends the loop
    //   before the read), the distance field (`v_cmpx_lt_f32` at 0x4e4) and the waves on the water.
    0x04e36794ef6fdf63, // CS_DenoiseShadowMask (0x310, 0x6e0)
    0x1963cfb471a3cf19, // CS_DenoiseShadowMaskPacked (0x488, 0x490)
    0x34d88edf583f3778, // CS_GeneratePrecisionVolumeDistanceField (0x4f0)
    0xd894b34b80070ea1, // CS_SurfaceWaveSimUpdate (0x40c)
    // - The shares of a list among the group's lanes: counters and places at the start of the memory, whose
    //   address register is set to 0 under the EXEC of the lanes that have a share.
    0x369cbe906ea72764, // CS_Visibility (0x4a0, 0x554)
    0xd44aa899b31c6491, // CS_CullWaterPatches (0xcfc, 0xe08)
    0xd24ad002f5250958, // CS_HighDetailDeltas_SelectOutputPatches (0x1ac)
    0xc042a10ed3428758, // CS_DefragHeap_Defrag (0xbc, 0x4f0)
    0xd89ff746914b8cf7, // CS_DefragHeap_Defrag (0xbc, 0x4f0)
    0xe5d3e62bd4dfc1fb, // CS_RelocateProjDecalTrailAlt (0xbc, 0x50c)
    0xfcd8b294ee41c57f, // CS_RelocateProjDecalTrailNodesAlt (0xbc, 0x4e8)
    0x39998898c90889b2, // CS_RelocateVfxStartIndexLocationAlt (0xbc, 0x4f4)
    // - The particles' makers: the triangles and edges kept in the group's memory, read by the lanes that
    //   found one (`v_cmpx_eq_u32 exec, -1, ..`); in the others the address register holds a corner's
    //   position or a mask.
    0x7842e2ce8ccd9280, // CS_EmitCounts_Dynamic_Triangle (5 reads, 0x1170-0x15f0)
    0xa40ae27594631121, // CS_EmitCounts_Dynamic_Edge (110 reads, 0x7c0-0x77a0)
    0x9fe711566bec0d0a, // CS_Emit_Dynamic_Model_Edge (119 reads, 0x880-0xabd8)
    0x18d957e62926ed3e, // CS_Emit_Dynamic_Model (22 reads, 0x1280-0x5258)
    0x407eca669212d400, // CS_Emit_Dynamic_Model_AttachMesh (22 reads, 0x11d8-0x2570)
    0x5e3dd99e0f067aee, // CS_Emit_Dynamic_Model_AttachMesh_Skinned (17 reads, 0x11d8-0x2d24)
    0xae0deeafe219c15c, // CS_Emit_Dynamic_Model_Skinned (17 reads, 0x12b8-0x5c28)
    0x57f1b81de55c2842, // CS_Emit_Dynamic_Model_EdgeHashGrid (16 reads, 0x1280-0x55a0)
    0x06cf47dbd76827cd, // CS_Emit_Static_Sphere (0x4128)
    0x9662515112a3f961, // CS_Emit_Static_Model (0x4d20)
    0xc9074ed53445fd20, // CS_Emit_Static_Model_Skinned (0x3bdc)
    0xcd5aaf9ca7c2d8ee, // CS_Emit_Static_Box (0x42a8)
    // - The trails of projected decals and the bolts of lightning: the nodes of a trail and the counts of the
    //   group, at addresses made under the EXEC of the lanes with a node (or from a loaded number of one).
    0x578751e8c1661b17, // CS_Lightning_PointSelection (20 reads, 0x1cc-0x3d0)
    0x98fef92f7a6d825e, // CS_SpawnLiquidTrail_SampleDecalRaycastTriangleTest_Nodes (8 reads, 0x6f4-0xa40)
    0xffa3a7645374474b, // CS_SpawnLiquidTrail_SampleDecalRaycastTriangleTest (8 reads, 0x6e4-0x1580)
    0xaeac9d880daff3ba, // CS_UpdateProjDecalTrailAttachment (44 reads, 0x7c8-0x2300)
    0xa09f0c1fae2b5ca3, // CS_UpdateProjDecalTrailAttachment_Nodes (28 reads, 0x7b0-0x19c8)
    0xf38f83439083b9ef, // CS_UpdateProjDecalTrailMeshIndices (4 reads, 0x2d0-0x4a0)
    0xa4cb3ce527ad8569, // CS_PackProjDecalTrailVertexBuffer (0x1c4, 0x308)
    // - The sun shadow's ray tiles, written out: the tile's flags and the counts of its class, read by the
    //   lanes of that class (0xfb4, 0x107c) at addresses made there.
    0x4e9b58cc637d9272, // CS_WriteRTClassificationResults (0xff4, 0x10b0, 0x10b8)
]
