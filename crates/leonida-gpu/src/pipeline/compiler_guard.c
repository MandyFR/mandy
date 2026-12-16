// The C half of `compiler_guard.rs`: one pipeline creation under structured
// exception handling, so that the AMD driver's shader compiler reading near
// address 0 fails that creation instead of ending the game. The whole guarded
// frame is C: no exception passes through a Rust one. Adapted from
// skuza-oss/vodka, GPL-3.0-or-later (see docs/credits.md).
#define COBJMACROS
#include <windows.h>
#include <d3d12.h>
#include <stdint.h>

typedef struct LeonidaCompilerFault {
    uintptr_t instruction;
    uintptr_t module_base;
    uintptr_t read_address;
} LeonidaCompilerFault;

// EXCEPTION_EXECUTE_HANDLER only for a read of the first 64 KiB made by the
// code of `compiler` itself. A write, a jump, a read elsewhere, another
// module's fault and any other exception go on as without the guard.
int leonida_compiler_filter(const EXCEPTION_RECORD *record, HMODULE compiler, LeonidaCompilerFault *fault) {
    MEMORY_BASIC_INFORMATION region;
    if (!record || !compiler || record->ExceptionCode != EXCEPTION_ACCESS_VIOLATION || record->ExceptionFlags != 0 ||
        record->NumberParameters < 2 || record->ExceptionInformation[0] != 0 ||
        record->ExceptionInformation[1] >= 0x10000 ||
        !VirtualQuery(record->ExceptionAddress, &region, sizeof(region)) || region.Type != MEM_IMAGE ||
        region.AllocationBase != (void *)compiler) {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    fault->instruction = (uintptr_t)record->ExceptionAddress;
    fault->module_base = (uintptr_t)compiler;
    fault->read_address = (uintptr_t)record->ExceptionInformation[1];
    return EXCEPTION_EXECUTE_HANDLER;
}

// The module is looked up at the fault: the driver may load it in the very
// creation that faults. Nothing is loaded and no reference is taken.
static int filter(const EXCEPTION_POINTERS *info, LeonidaCompilerFault *fault) {
    if (info->ExceptionRecord->ExceptionCode != EXCEPTION_ACCESS_VIOLATION) {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    return leonida_compiler_filter(info->ExceptionRecord, GetModuleHandleW(L"amdxc64.dll"), fault);
}

HRESULT leonida_guarded_compute(ID3D12Device *device, const D3D12_COMPUTE_PIPELINE_STATE_DESC *desc, REFIID iid,
                                void **out, LeonidaCompilerFault *fault) {
    __try {
        return ID3D12Device_CreateComputePipelineState(device, desc, iid, out);
    } __except (filter(GetExceptionInformation(), fault)) {
        *out = NULL;
        return E_FAIL;
    }
}

HRESULT leonida_guarded_graphics(ID3D12Device *device, const D3D12_GRAPHICS_PIPELINE_STATE_DESC *desc, REFIID iid,
                                 void **out, LeonidaCompilerFault *fault) {
    __try {
        return ID3D12Device_CreateGraphicsPipelineState(device, desc, iid, out);
    } __except (filter(GetExceptionInformation(), fault)) {
        *out = NULL;
        return E_FAIL;
    }
}

HRESULT leonida_guarded_stream(ID3D12Device2 *device, const D3D12_PIPELINE_STATE_STREAM_DESC *desc, REFIID iid,
                               void **out, LeonidaCompilerFault *fault) {
    __try {
        return ID3D12Device2_CreatePipelineState(device, desc, iid, out);
    } __except (filter(GetExceptionInformation(), fault)) {
        *out = NULL;
        return E_FAIL;
    }
}
