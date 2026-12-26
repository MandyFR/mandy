// no_rays.hlsli - put ahead of a replacement that traces, for the build whose rays all miss (`no-rays/`, made by
// apps/leonida/build.rs): `RayQuery` is this from here on. Nothing of it asks the card for a ray query, so a card without
// them (DirectX ray tracing 1.1) takes the program, and every other thing it writes it writes as it does for a ray that
// found nothing. No source includes it.

template <uint FLAGS>
struct NoRays
{
    // (What the title's programs ask of a ray they sent, whatever came of it.)
    float3 origin;
    float3 direction;
    float furthest;

    void TraceRayInline(RaytracingAccelerationStructure structure, uint flags, uint mask, RayDesc ray)
    {
        origin = ray.Origin;
        direction = ray.Direction;
        furthest = ray.TMax;
    }
    bool Proceed() { return false; }
    void Abort() {}
    void CommitNonOpaqueTriangleHit() {}

    uint CommittedStatus() { return COMMITTED_NOTHING; }
    float3 WorldRayOrigin() { return origin; }
    float3 WorldRayDirection() { return direction; }
    // (As a ray query has it where nothing was met.)
    float CommittedRayT() { return furthest; }

    // Read of no hit: zeros, as the programs have it that ask first.
    uint CandidateType() { return CANDIDATE_NON_OPAQUE_TRIANGLE; }
    float CandidateTriangleRayT() { return 0.0; }
    bool CandidateTriangleFrontFace() { return false; }
    float2 CandidateTriangleBarycentrics() { return 0.0; }
    uint CandidateInstanceIndex() { return 0; }
    uint CandidateInstanceID() { return 0; }
    uint CandidateInstanceContributionToHitGroupIndex() { return 0; }
    uint CandidateGeometryIndex() { return 0; }
    uint CandidatePrimitiveIndex() { return 0; }
    bool CommittedTriangleFrontFace() { return false; }
    float2 CommittedTriangleBarycentrics() { return 0.0; }
    uint CommittedInstanceIndex() { return 0; }
    uint CommittedInstanceID() { return 0; }
    uint CommittedInstanceContributionToHitGroupIndex() { return 0; }
    uint CommittedGeometryIndex() { return 0; }
    uint CommittedPrimitiveIndex() { return 0; }
    float3x4 CommittedObjectToWorld3x4() { return (float3x4)0; }
};
#define RayQuery NoRays
