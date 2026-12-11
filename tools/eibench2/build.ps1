# Compiles the benchmark's shaders into cso\, builds it and runs it. Run from this folder.
$dxc = (Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\10.*\x64\dxc.exe" | Sort-Object FullName | Select-Object -Last 1).FullName
New-Item -ItemType Directory -Force cso | Out-Null
& $dxc -nologo -T cs_6_5 -E main -Fo cso\cs.cso cs.hlsl
& $dxc -nologo -T ms_6_5 -E main -D VARIANT=1 -D LONG=0 -D BIG=1 -Fo cso\msbig.cso ms.hlsl
foreach ($i in 0..63) { foreach ($k in @(@('s', 0), @('l', 1))) {
  & $dxc -nologo -T ms_6_5 -E main -D VARIANT=$i -D "LONG=$($k[1])" -D BIG=0 -Fo "cso\ms$($k[0])$i.cso" ms.hlsl
  & $dxc -nologo -T ps_6_5 -E main -D VARIANT=$i -D "LONG=$($k[1])" -Fo "cso\ps$($k[0])$i.cso" ps.hlsl
} }
cargo run --release
