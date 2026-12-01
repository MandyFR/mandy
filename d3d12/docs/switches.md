# The D3D12 runtime's `LEONIDA_*` variables

The list is made from the sources and is not committed, so that it cannot conflict. Make it, or ask for one name:

```powershell
python -I tools/d3d12_switches.py
```

```powershell
python -I tools/d3d12_switches.py --name HEAP_READS
```

The first command writes `d3d12/docs/switches.generated.md`: where each name is read, whether it is a switch, whether
`LEONIDA_AB` can turn it, whether the launcher sets it, and the comment that names it. It says nothing of what a switch
gains: for that read [findings.md](findings.md) first, and
[how to measure frame rates](../../docs/measuring_fps.md) before trying one.

A merge from Mandy, which commits the list, conflicts on this page: keep this text.
