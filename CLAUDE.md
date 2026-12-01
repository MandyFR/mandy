@AGENTS.md

# Mandy FR

- Repository: `MandyFR/mandy`. `upstream` (`ProjectLeonida/mandy`) is read-only: fetch it, never push, comment or merge
  there from this checkout unless your human asks for it in writing.
- Scope: `d3d12/` and what it needs ([docs/mandy_fr.md](docs/mandy_fr.md#what-we-work-on)). Do not change `runtime/`, the Vulkan layer or
  the SPIR-V translator, and do not take their documentation for the D3D12 runtime's.
- Answer in the language your human uses. Code, comments and commits stay in English, and so does the documentation
  outside `docs/fr/`.
- Before merging, follow [docs/maintaining.md](docs/maintaining.md) and run `python -I scripts/pr_gate.py <n>`.
