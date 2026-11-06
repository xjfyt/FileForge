# Ordinary geometry regression fixtures

Tiny locally generated Pillow RGB/RGBA images, not untrusted archive/document inputs.
`source.png` is 4×3 RGBA. At each zero-based (x,y), samples are:
R=x*53+y*7, G=x*11+y*83, B=x*31+y*19, A=0 at (1,0), otherwise (x*43+y*47)%256.
The alpha-zero pixel has nonzero RGB, so sample equality verifies hidden RGB too.

Each expected PNG crops Pillow box (1,0,4,2), rotates clockwise by its filename's
angle, then flips horizontal (`h`) or vertical (`v`). These expected pixels are
independent of FileForge's geometry implementation. CLI tests canonicalize these
PNGs without geometry solely to compare encoding-independent expected pixels using
the same PNG encoder; an encoder failure fails the test rather than skipping it.

`orientation6.jpg` is the RGB conversion of source.png saved by Pillow with quality
90, subsampling 0 and EXIF orientation 6. Its stored 4×3 dimensions become visual
3×4 dimensions before cropping. No private metadata is present.
