# Profil PGO du moteur Natif, RTX 5070 Ti, pour la 2.2.6

Demandé dans 14049, livraison comme dans 14060. Branche prévue : `pgo/5070ti-2.2.6`.

| | |
|---|---|
| Commit | `e656aef1d5f4a2496e3d9d60db69509e35dbf398` (`main`), rien d'autre dedans |
| Moteur | Natif seulement. **Pas de Stable sur cette carte** (14049) |
| Fabrication | `scripts/build_native.ps1 -Train`, Rust 1.98.1, puis `llvm-profdata merge` de la même version |
| Fichier | `5070ti-natif-e656aef1d5.profdata.xz`, 1 871 864 octets |
| SHA-256 du `.xz` | `c0a847af5c3720e347674e669c276900983896c5363d580ab4ab208cef64b495` |
| SHA-256 une fois ouvert | `67f3a8762e7c7fbe33d06e6f90d49724b8a5f4eaf2d4e2f7568efd23149a0360`, 18 005 664 octets |
| Compteurs | 56 978 fonctions, 500 451 blocs, 269 292 400 467 passages comptés |

## La partie

- VIrage 1.0.0 (pas 1.1.0, accepté dans 14060), trajet `fast-drive`, de jour et de nuit : 206 s à 150 km/h, puis 140 s à 220 km/h. 13 849 images en 346 s.
- 2560x1440 en fenêtre, DLSS Qualité, Series X, ray tracing d'office, sans mod ni génération d'images. Pilote 621.47.
- Les shaders étaient prêts avant (110 151 sur 110 151). Une première partie courte a été jouée avant, ses compteurs sont jetés. Le profil vient d'une seule partie, celle du trajet.
- Aucune carte perdue, aucun arrêt. Le profil est écrit une fois par minute, 6 fois ici. VIrage ferme le jeu d'un coup à la fin : les 13 dernières secondes du trajet n'y sont pas.

## À savoir

- 40 images par seconde en moyenne : c'est la version qui compte, **ce n'est pas une mesure de vitesse**. VIrage la dit « contaminée » : de petites lectures de fichiers tournaient à côté. Cela ne change pas ce que notre code fait.
- Le passage de Rust 1.98.1 à une autre version, ou d'autres commits par-dessus, font perdre une partie du profil : à contrôler à la fusion.
- Aucun chemin local ni donnée du jeu dans le fichier (cherché). Pas de journal joint.
