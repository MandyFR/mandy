// 3d002bca51069e01, compute: a 13-tap blur along x that holds bright texels back.
#define ALONG x
#define ACROSS y
#define LINE 24u    // 20 texels of a line
#include "bright_blur.hlsli"
