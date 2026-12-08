; Global loads and stores of two to four dwords whose address runs past the end of a 64 KiB page: v[4:5] holds
; 0x3_0000FFF8, so dwords 2 and 3 of an x4 lie at 0x3_00010000 and up, in the next page. The console reads and
; writes them in address order whatever the page; the D3D12 translator (leonida-shader lower.rs memory_group)
; once took them from the first page's host copy. Hand-written.
	global_load_dwordx2 v[10:11], v[4:5], off offset:4
	global_load_dwordx3 v[10:12], v[4:5], off offset:4
	global_load_dwordx4 v[10:13], v[4:5], off
	global_load_dwordx4 v[10:13], v[4:5], off offset:4
	global_store_dwordx2 v[4:5], v[6:7], off offset:4
	global_store_dwordx4 v[4:5], v[6:9], off
