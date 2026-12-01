# Contribuer

[English](../../CONTRIBUTING.md)

On travaille seulement sur `d3d12/` et ce qu'il lui faut ([détail](README.md#ce-quon-fait)). Pas de Vulkan.

La version complète est [CONTRIBUTING.md](../../CONTRIBUTING.md), en anglais. Voici le chemin court.

1. **Réserver.** Cherche l'issue ouverte « Coordinating who works on what », lis les réservations et les PR ouvertes,
   puis commente `claiming: <ID ou une ligne>`. Si c'est déjà pris, on aide ou on attend.
2. **Une branche, un sujet.** Pars de `main` à jour. Un deuxième sujet va dans une deuxième PR.
3. **Un test.** Il échoue sur `main` et passe avec ton changement. Seule la doc n'en a pas besoin.
4. **Contrôler avant de commiter.**

   ```powershell
   python -I scripts/check_no_game_data.py FICHIER
   ```

5. **Ouvrir la PR.** Remplis le modèle : réservation, ce que tu as testé, carte et pilote, IA utilisée ou non.
   Commente `done: <ID> -> #<PR>` dans l'issue.
6. **Après.** Réponds aux questions. Tout nouveau commit annule les vérifications déjà faites. En cas de conflit,
   fusionne `main` dans ta branche ; pas de force-push une fois la relecture commencée.

Ce qu'on ne publie jamais : fichiers du jeu, shaders sous toutes leurs formes, sauvegardes, captures d'écran, journaux
qui les citent, chemins de ton PC, clés ou jetons.
