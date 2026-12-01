# Jouer

[English](../../README.md#playing-it)

Traduction courte de la partie « Playing it » du [README](../../README.md), qui fait foi. Le
[guide de démarrage traduit](../i18n/fr/quickstart.md) décrit l'ancienne construction complète : il n'est pas utile pour
jouer, et son état des lieux est dépassé.

## Ce qu'il faut

- **Ta propre copie** du paquet Xbox Series, version 1.0.2.1, déjà lisible sur le disque.
- Windows 10 ou 11 (x64) et un processeur avec AVX2.
- Une carte Direct3D 12 avec shader model 6.6 et mesh shaders, NVIDIA ou AMD.
- [Rust](https://rustup.rs/) et Visual Studio 2022 Build Tools, « Développement Desktop en C++ ».
- [Python 3.12 ou plus](https://www.python.org/downloads/) pour la fenêtre du lanceur (facultatif).

## Démarrer

1. Télécharge le dépôt :

   ```powershell
   git clone https://github.com/MandyFR/mandy
   ```

2. NVIDIA : lance une fois `d3d12\Get-NVIDIA-DLSS.cmd`. Windows 10 : lance une fois `d3d12\Get-D3D12.cmd`.
3. Lance `Launcher.bat` et appuie sur PLAY, ou :

   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\play-d3d12.ps1 -Game "D:\chemin\du\paquet"
   ```

Le premier démarrage construit le programme puis traduit les shaders : c'est long une seule fois. Après un tout premier
démarrage, si un personnage n'a pas de visage, quitte et relance.

Les réglages sont dans le lanceur et sur **F1** en jeu. Les options de `play-d3d12.ps1` sont dans le README.
