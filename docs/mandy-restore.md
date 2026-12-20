# Ce que Mandy avait, à remettre sur la nouvelle base

*Inventaire du 10/12/2026, fait en lecture seule.*

- **Ancienne base** : tag `avant-fork-0912`, commit `825b1ccecc`. C'est la beta passée dans main le 09/12 (PR #3666), lue dans `leonida-wt-prog`. Les chemins `d3d12/...`, `tools/...` et `scripts/...` sont ceux de ce tag.
- **Nouvelle base** : `leonida-fork`, commit `40a674b` (l'autre port, v1.3.0, renommé). Ses chemins n'ont pas de préfixe `d3d12/`.
- **Comment l'état a été vérifié** : par grep (noms `LEONIDA_*`, fonctions, fichiers). Sur 979 interrupteurs de l'ancienne base, 99 ont le même nom dans la nouvelle.
  - « déjà là » : même fonction trouvée dans le code.
  - « équivalent : … » : la nouvelle base a autre chose qui rend le même service.
  - « absent » : rien de tel trouvé.
  - « à vérifier » : grep pas assez concluant.
- **Mesures** : elles viennent de `beta-defaults.txt`, `BETA.md`, `CHANGELOG.md`, `d3d12/docs/findings.md`, `runs_4070.md`, `etat_chantiers.md` et `CHANGELOG_NUIT_0912.md`. « n=1 » veut dire une seule passe.
- **Priorités** :
  - haute = ce qui manque aux joueurs ou à l'équipe dès la première version ;
  - moyenne = utile, mais après ;
  - basse = confort ou déjà presque couvert ;
  - ne pas remettre = remplacé par la nouvelle base, abandonné ou mesuré perdant.

---

## À remettre en premier

1. **Précompilation complète obligatoire avant le jeu, au 1er lancement** (`first_start.rs`, `leonida first-start`, `leonida warm` en processus séparés).
   - La nouvelle base compile pendant le jeu et bloque les entrées jusqu'à 100 % (« menu hold »). C'est ce qu'OreoFR a refusé le 08/12.
2. **Liste livrée `pipeline-recipes.bin`** (94 156 clés) et son import dans le carnet d'un joueur neuf.
   - La nouvelle base ne livre que 1 981 clés « précoces ».
   - Mesure : 23,6 contre 12,8 fps réels médians, p10 2,0 contre 0,2, 0 pipeline fait en jeu.
3. **Le launcher Mandy, dans le launcher Tauri retenu le 09/12** : JOUER, canal main/beta avec mises à jour, langues, lien avec le menu du jeu.
   - La nouvelle base n'a que des `.bat`.
4. **Barre de précompilation sous JOUER**, avec la ligne « N of M pipelines (x %), about … left » et le marqueur d'arrêt (fermer ≠ échec).
5. **Préréglage Auto** selon la VRAM, la RAM et le portable (5 paliers).
   - Avec lui : RT automatiquement coupé sur 8 Go. ~~Résolution de sortie automatique plafonnée à 1440p sur 8 Go~~ : non repris, décision d'Oreo (10/12).
6. **Diagnostics joueurs** : mode Diagnostic, « Copier mes infos », paquet de bug et contrôle des fichiers du jeu avant JOUER (manifeste de 108 fichiers).
   - La nouvelle base a `zip-logs`, mais pas le contrôle des fichiers.
7. **AMD** : FSR 4 et FSR 3.1 y sont. Restent à vérifier, puis remettre si absents :
   - Anti-Lag 2 : la nouvelle base ne le cite que dans sa note de release « AMD test », il n'était pas dans le code : porté (`crates/leonida-gpu/src/antilag.rs`, en opt-in comme dans le code de Mandy, `LEONIDA_ANTILAG2=1`, seulement sur une carte AMD) ;
   - la génération d'images FSR choisie toute seule sur AMD : vérifiée, déjà là, rien à remettre. Sans générateur nommé, FSR prend la place de DLSS là où NGX n'en offre pas (`dlssfg.rs`, `choose`) ; le runtime d'AMD fait tourner la plus récente que la carte a (FSR 4 sur RDNA 4, sinon 3.1, `fsrfg.rs`) ; le launcher installe les DLL d'AMD (`runtimes.rs`) ; et `leonida recommend` propose la FG 2x sur les RDNA 2, 3 et 4 de 12 Go et plus (`recommend.rs`). Mandy (#3465, `play-nvidia.ps1`) l'allumait sur toutes les cartes AMD : la beta laisse les 8 Go de côté sur rapports de joueurs (fréquence de base trop basse), ce choix est gardé.
8. **Étiquettes de pipelines** (`LEONIDA_PIPELINE_TAGS=1`, `pipeline-tags.txt`) et l'export `leonida pipeline-list`, pour faire grossir la liste livrée depuis les PC des joueurs.
9. **Banc de mesure** : mod autopilote et banc, `LEONIDA_AB` (phases dans un même run), enregistrement et relecture des manettes, scripts de porte (`game-gate.ps1`, `game-abba.ps1`).
   - Sans eux, on ne pourra mesurer aucune remise.
10. **Garde-fous mémoire visibles du joueur** :
    - avis à l'écran quand Windows n'a plus que 2 Go de mémoire allouable (commit) (`LEONIDA_LOW_COMMIT_MB`) : remis (`crates/leonida-gpu/src/low_commit.rs`) ;
    - marge de 512 Mo sous le budget VRAM des cartes de moins de 7,5 Go (`LEONIDA_VRAM_MARGIN_MB`) : remise (`crates/leonida-gpu/src/cardmem.rs` ; ici : cartes de moins de 9 000 Mo de mémoire dédiée, voir le tableau plus bas) ;
    - ~~FG coupée avec RT sur Series X sous 20 Go (`LEONIDA_FG_WITH_RT`)~~ : non repris, décision d'Oreo (10/12).

---

## 1. Launcher

| Élément | Pour le joueur | Où c'était | Interrupteur (défaut) | Mesure / preuve | Nouvelle base | Priorité |
|---|---|---|---|---|---|---|
| Launcher Mandy (fenêtre Tk, rail, cartes) | Une seule fenêtre pour jouer, régler et mettre à jour | `tools/leonida_launcher.py` (11 879 l.), `Launcher.bat`, `docs/launcher.md` | — | en service chez les joueurs | absent (`docs/launchers/*.bat` seulement) | **haute** : à refaire dans le launcher Tauri retenu, pas en Tk (CustomTkinter abandonné) |
| JOUER : release par défaut, diag en mode Diagnostic | Lance le jeu sans réglage à faire | `runtime_build`, `play_command` | — | — | équivalent : `series-s.cmd` / `series-x.cmd`, exe déjà compilé | moyenne : le bouton est à refaire, le build chez le joueur ne l'est pas |
| Canal main/beta et « Mettre à jour Mandy » | Passer de stable à beta, garder son état (branche `backup/before-update-…`), contrôle tout seul toutes les 30 min, le launcher se relance s'il a changé | `update_status`, `branch_menu*`, `run_update`, `restart_due`, `beta_folder` | `repo_dir`, branche | #3425, #3427 | absent : releases zip Stable / AMD test / Linux test (`docs/releases.md`) | **haute** : « canal de mise à jour » noté le 09/12 |
| Barre de précompilation sous JOUER | Voir où en est la préparation et le temps restant | ligne `@progress pipelines` (`PIPELINE_PROGRESS`), ~l. 8428 ; `feat/precompile-progress` | — | vue en vrai le 09/12 : « 25 % - encore environ 14 min » | porté : lignes `@progress shaders` / `@progress pipelines` de Mandy (`warm.rs`, `translate.rs`, sous `MANDY_LAUNCHER=1`) ; le compteur dans la fenêtre du jeu est supprimé ; le launcher de beta pose `MANDY_LAUNCHER=1` et lit `@progress` (0bd9dff1b, 9b21a942e) | **haute** |
| Marqueur d'arrêt de la précompilation | Fermer pendant la précompilation n'est pas compté comme un plantage | `STOP_MARKER` (`%TEMP%\leonida-stop-<pid>.flag`), `warm.rs` | `LEONIDA_STOP_MARKER` | tests warm 34/0 | porté (`warm.rs`, comme dans Mandy) | moyenne : seulement si la précompilation tourne hors du jeu |
| Préréglage Auto | Bons réglages dès le 1er lancement selon la VRAM, la RAM et le portable | `auto_pick`, `auto_tier` (paliers 5,5 / 9 / 14 / 20 Go ; plafond RAM ≤ 16 Go ; portable ≤ palier 2) | `auto_offered` | mélange de mesures Mandy et d'un autre port (commentaire l. 4280-4315) | équivalent manuel : tableau par VRAM dans `docs/setup-and-quickstart.md` | **haute** |
| Avertissement FG 8 Go et ligne RT (auto coupée ≤ 8 Go) | Évite le manque de VRAM | `fg_memory_warning`, `rt_quality_runs`, `settings_rules` | `LEONIDA_RT_QUALITY=auto` | 4070 : RT Medium 14,8 → 11,4-11,9 fps | absent | moyenne |
| Note mémoire Series X et étapes du fichier d'échange | Explique les sorties quand Windows n'a plus de mémoire allouable (commit) | `memory_note`, `page_file_steps`, `docs/windows-memory.md` | — | Series X ≈ 59 Go de commit (commentaire) | équivalent : `docs/troubleshooting-and-crashes.md` (fichier d'échange) | moyenne |
| Contrôle des fichiers du jeu | Refuse une copie incomplète avant JOUER (tailles) ; contrôle SHA-256 complet dans Outils | `check_game_files`, `full_check_game_files`, `game/xbox-1.0.2.1.json`, `tools/manifest_verifier.py` | `LEONIDA_SKIP_FILE_CHECK` | cas réel : 46 `ttpf` manquants → arrêt à l'intro sans explication | absent | **haute** |
| Mode Diagnostic (cadre rouge) | Un seul interrupteur pour un rapport : build diag, `-Log`, DRED | Réglages, `dred_next_play` | `LEONIDA_D3D12_DRED` | — | équivalent partiel : `LEONIDA_D3D12_DRED`, Aftermath, `zip-logs` | moyenne |
| Copier mes infos, paquet de bug | Un rapport complet en un clic (carte, pilote, branche, commit, plantage) | `bug_report_text`, `save_bug_pack`, `bug_report_info` | — | — | équivalent : `leonida.exe zip-logs` (`apps/leonida/src/ziplogs.rs`) | moyenne : à brancher sur un bouton |
| Page Commandes (clavier et souris) | Changer les touches sans éditer de fichier | `KbmEditor`, `kbm_*` | — | — | équivalent : F1 → Touches et `controls.ini` | basse |
| Page Mods | Activer ou couper les mods | `list_mods`, `set_mod_enabled` | `LEONIDA_MODS` | — | équivalent partiel : chargeur DLL/ASI `mods\`, sans page | basse : page Mods déjà repoussée après la release |
| Page Sauvegardes et import | Voir et importer ses sauvegardes ; sauvegardes beta à part | `_saves_module`, `beta_saves_variable` | — | — | équivalent partiel : guide de migration (`docs/setup-and-quickstart.md` §4) | basse |
| Langues du launcher (en, fr, es, pt, de) | Launcher dans sa langue, transmise au jeu | `tools/launcher_i18n/*.json`, `pick_language` | `LEONIDA_LANGUAGE` | test des clés | équivalent : `locales/` (11 langues) pour l'exe, `LEONIDA_LANGUAGE` | moyenne : à reprendre dans le nouveau launcher |
| Lien launcher ↔ menu du jeu | Un réglage fait dans l'un se retrouve dans l'autre | `sync_menu`, `decide_menu_sync`, `menu_file` | — | — | équivalent : `settings.ini` partagé (notes du 09/12) | moyenne : à brancher dans le nouveau launcher |
| Profil NVIDIA du tas de shaders (fenêtre d'aide) | Évite les plantages liés au tas de shaders | `nv_heap_*`, `nv_profile_answer` | `LEONIDA_NV_HEAP_ASK` | #3637 | déjà là : `leonida.exe nv-profile`, `2-Fix-NVIDIA-ShaderHeap-RunAsAdmin.bat` | basse |
| État du cache NVIDIA, conseil « Shader Cache Size illimité » | — | `nv_cache_status` | — | — | absent | ne pas remettre : seuls les blobs comptent maintenant (OreoFR, 09/12) |
| Menu Direct3D 12 (choix de l'Agility SDK) | Choisir la version du runtime D3D12 | `d3d12_menu`, `d3d12/scripts/get-d3d12.ps1` | — | #3330 | à vérifier : `apps/leonida/src/agility.rs` (`LEONIDA_AGILITY`) | basse |
| Page Nouveautés | Ce que la mise à jour a apporté | `parse_changelog`, `news_*` | — | — | absent | basse |
| Vider le cache de shaders (Outils) | Repartir propre après un souci | `clear_shader_cache` | — | — | à vérifier | basse |
| Installation Git, Rust et Build Tools ; Mandy-Setup.exe ; Pillow | Construire le runtime sur le PC | `tools/mandy_deps.py`, `release.yml` | — | — | sans objet : exe déjà compilé | ne pas remettre (sauf si on garde le build chez le joueur) |
| Raccourci bureau, reprise TLS de git, copie zip → git | — | `make_desktop_shortcut`, `tls_retry`, `zip_to_clone` | — | — | absent | ne pas remettre : lié à git |
| Page Runtimes, rendu « verre » Pillow | — | `tools/runtimes.py`, `.json` | `LEONIDA_LAUNCHER_FLAT` | — | absent | ne pas remettre : retrait demandé par OreoFR le 09/12 |
| Téléchargement des fichiers DLSS / Streamline / FSR | Récupère les DLL des fournisseurs | `Get-NVIDIA-DLSS.cmd`, `d3d12/scripts/get-nvidia-sdks.ps1`, `get-amd-fidelityfx.ps1` | — | — | équivalent : `LEONIDA_DLSS_PATH` et `LEONIDA_FSR_PATH` posés par `series-*.cmd` | basse : vérifier d'où viennent les DLL |

## 2. Précompilation et pipelines

| Élément | Pour le joueur | Où c'était | Interrupteur (défaut) | Mesure / preuve | Nouvelle base | Priorité |
|---|---|---|---|---|---|---|
| Précompilation complète avant le titre | Plus de compilation en jeu ; les plus lents et les plus dessinés d'abord | `apps/leonida/src/warm.rs` (`leonida shaders`, `leonida warm`, processus séparés) ; `play-nvidia.ps1` | `-NoPrecompile`, `-PrecompileUsed` | test nouveau joueur 4070 : 0 pipeline fait en jeu après | porté : `leonida shaders`, `leonida warm` (`warm.rs` de Mandy, processus séparés) ; le préchargement en jeu, l'attente des phases de rendu et le blocage des entrées sont supprimés | **haute** : « tout précompiler avant, pas de menu hold » (08/12) |
| 1er lancement obligatoire, natif | Même sans launcher, l'exe lance la précompilation avant le titre si la liste est due ; marque BLAKE3 ; après 2 échecs on laisse jouer | `apps/leonida/src/first_start.rs`, `%LOCALAPPDATA%\Leonida\recipes-done.txt` | `LEONIDA_FIRST_START_TRIED` (chez Mandy) ; ici `run --first-start-tried` | 4070 cache neuf : 89 786 pipelines en 20 min ; chemin launcher : 93 397 en 23 min | porté : `first_start.rs` de Mandy, note `recipes-done.txt` dans le dossier des pipelines (par liste livrée, traduction et pilote, l'empreinte du carnet, par le source qui nomme les blobs et par les shaders de remplacement, leurs fichiers et non leur dossier ; après une mise à jour du pilote, toute la liste est compilée de nouveau, le dossier des blobs étant propre à chaque pilote (la précompilation de Mandy refaisait aussi toute la liste : ses marques suivaient le pilote) ; refait aussi quand le jeu a rencontré en jouant des pipelines pas encore faits, ceux du carnet comme ceux qu'il a appris ; une seule fois par liste sans dossier de blobs ; noté `failed` s'il reste des pipelines non faits, deux essais), recettes livrées mises dans le carnet par `LEONIDA_PIPELINE_RECIPES` (de Mandy) ; `LEONIDA_FIRST_START_TRIED` n'est plus lu (une variable restée dans l'environnement sautait le 1er lancement à chaque démarrage), remplacé par l'option `--first-start-tried` de `run` | **haute** |
| Liste livrée `pipeline-recipes.bin` | Un joueur neuf précompile ce que nos tournées ont vu (clés, états et hashs, aucun shader) | `d3d12/pipeline-recipes.bin` (56,6 Mo), `apps/leonida/src/recipes.rs`, `pipeline/known/recipes.rs` | `LEONIDA_PIPELINE_RECIPES` (allumé par le script) | sans / avec : 12,8 → 23,6 fps réels médians, p10 0,2 → 2,0 ; ~33 min de précompilation au 1er run | porté : le fichier de Mandy tel quel (`/pipeline-recipes.bin`), `recipes.rs` et `known/recipes.rs` de Mandy ; clés comparées : 93 614 sur 93 723 les mêmes ; les 109 autres sont le second exemplaire d'une paire (218 recettes à bornes de profondeur sans test de profondeur : 109 pipelines, chacun sous la clé de la nouvelle base et sous celle de Mandy, ` depth-bounds-always`) ; les 433 jumeaux masqués deviennent des variantes « quad mask », lus sous la clé que le jeu leur donne | **haute** |
| Carnet des pipelines | Garde tout ce que le titre a créé, pour le refaire à l'avance | `pipeline/known.rs`, `known-pipelines.bin`, `learned-pipelines.bin` | `LEONIDA_PIPELINE_BOOK=1` (posé par le script) | — | porté : `known.rs` de Mandy (le titre note chaque création, le jeu apprend les variantes « quad mask »), en place de la capture de la nouvelle base et de son manifeste | moyenne |
| Blobs pour tous les pipelines précompilés | Rien n'est perdu si le pilote vide son cache | `pipeline/blobs.rs`, `warm.rs` (`into_blobs`) | sans interrupteur (65b901150b) | ~94 000 pipelines ≈ 2,7 Go | porté : `blobs.rs` et `library.rs` de Mandy, dossier `blobs-<vendeur>-<carte>-<pilote>-<hash>` ; les dossiers de la nouvelle base restent sur le disque, non lus | basse |
| Étiquettes et export de la liste | Chaque run note clés, réglages et lenteurs, pour fusionner les listes de plusieurs PC | `pipeline/tags.rs`, `leonida pipeline-list`, `d3d12/docs/pipeline-list.md` | `LEONIDA_PIPELINE_TAGS=1` (beta) | revue ACCEPT Tweek ; un verrou par nouvelle clé | absent | **haute** |
| Ligne de progression | « N of M pipelines (x %), spent, about … left », au plus 4 lignes/s | `warm.rs` (6e525131d7) | — | — | équivalent partiel : compteur dans la fenêtre | moyenne : la barre du launcher en dépend |
| `warm-bad.txt`, `LEONIDA_WARM_BAD_FP` | Un pipeline qui fait planter le compilateur est écarté ; un arrêt demandé n'accuse rien | `warm.rs` | `LEONIDA_WARM_BAD_FP` (off) | correctif d'Enlighted 5f2073ba6 | à vérifier | basse |
| `PIPELINE_PREFETCH`, `SIBLINGS`, `SCREEN_EARLY` | Lancer plus tôt les pipelines dont on aura besoin | `pipeline/make.rs` | off dans le code, `=1` en beta | `SCREEN_EARLY` : +4 % fps (3090, changelog) | équivalent partiel : liste précoce et préchargement | basse : sert peu après une précompilation complète |
| `PIPELINE_SAVE_EVERY`, bibliothèque de pipelines | — | `pipeline/library.rs` | 20 s | — | sans objet | ne pas remettre : bibliothèque retirée (57de234da7) |
| Cache NVIDIA pris pour « plein » à tort | — | `drivercache.rs` (#3511) | — | — | sans objet | ne pas remettre |
| Attente d'un pipeline pas prêt | Le draw attend au lieu de sauter | `play-nvidia.ps1` | `LEONIDA_PIPELINE_WAIT_MS=10000` | — | déjà là : `LEONIDA_PIPELINE_WAIT_MS` | basse |
| Flou de mouvement coupé par défaut | Plus de traînées en blocs à bas fps | `LEONIDA_SKIP_PIPELINES` (`CS_MotionBlurDownSample*`), `-MotionBlur` | coupé par défaut | tours de caméra enregistrés (README d3d12) | équivalent : réglage `motion_blur` (F10) et `LEONIDA_SKIP_PIPELINES` | basse : vérifier le défaut |
| Règles du traducteur Mandy | Corrigent des bugs d'image | `crates/leonida-shader/src/emit/lower.rs`, `lds_exact.rs`, `shader_cache.rs` | `LDS_EXACT_FIRST`, `LDS_BOUNDS` (+ `_EXEMPT`), `CVT_SATURATE`, `DIV_FIXUP_ZERO_FIRST`, `MESH_LOOP_EXITS`, `LSHL_ADD_SCC` (tous allumés), `PAIRED_FOR` (55 programmes), `v_rcp_f32`, FSSM brut 0x0c | tests unitaires ; #3420 : 417 → 14 barrières | à vérifier une par une : traducteur propre à la nouvelle base, règles `emit/by_hash/` | moyenne : ne reprendre que les bugs encore visibles (pluie NVIDIA, sol noir, disque noir du soleil, émetteurs de particules) |
| Échantillonneurs statiques linéaires | — | `pipeline/samplers.rs` | `LEONIDA_STATIC_SAMPLERS_LINEAR=PS_Composite` | — | à vérifier (`pipeline/samplers.rs` existe) | basse |

## 3. Rendu et image

| Élément | Pour le joueur | Où c'était | Interrupteur (défaut) | Mesure / preuve | Nouvelle base | Priorité |
|---|---|---|---|---|---|---|
| DLSS à la place de l'upscaler du jeu, DLAA à 100 %, preset | Image nette et plus rapide | `leonida-gpu/src/dlss.rs`, F1 | `LEONIDA_UPSCALE=dlss`, `LEONIDA_DLSS_PRESET` | — | déjà là : `upscaler`, `upscaler_mode`, `LEONIDA_DLSS_PRESET` | basse |
| Netteté | Image moins molle | F1 « Sharpness » | `LEONIDA_SHARPEN` (0,6) | — | déjà là : `upscaler_sharpening` | basse |
| Biais de mip pour le DLSS | Textures plus fines quand le DLSS agrandit | `mip_bias.rs`, `descriptor/host.rs` | `LEONIDA_MIP_BIAS=1` (beta) | 86 échantillonneurs biaisés vus en jeu ; pas de mesure fps | équivalent probable : biais réglé par l'upscaler (`hooks.rs` `mip_bias`) et `manual_mip_bias` | basse |
| HDR10 | HDR si Windows l'a sur cet écran, sinon SDR | `host/hdr.rs`, `compose.rs` | `LEONIDA_HDR=1` (beta), `PAPER_WHITE` 150, `MAX_NITS` | testé en jeu par OreoFR le 05/12 : OK | déjà là : `crates/leonida-gpu/src/hdr.rs`, **à activer exprès** (`LEONIDA_HDR=1`) | moyenne : décider du défaut |
| Exposition, éclaircissement des ombres, état HDR dans F1/F3 | Régler la luminosité en direct | `compose.rs`, F1 | `LEONIDA_EXPOSURE`, `LEONIDA_SHADOW_LIFT` | — | exposition déjà là (`exposure`) ; `SHADOW_LIFT` absent | basse |
| Génération d'images DLSS | 2x par défaut sur RTX 40/50, HUD sans fantôme, nos menus par-dessus | `fg.rs`, `dlssfg.rs`, `fg/alone.rs` | `LEONIDA_FG_LIMIT_FPS` (200), `LEONIDA_FG_HUDLESS`, `LEONIDA_HUD_AFTER_FG` | 5090 : 41,1 → 37,8 calculés, ~75 affichés | déjà là : `dlssfg.rs`, `mfg.rs` (2x-6x), `hudless.rs` | basse : vérifier la limite |
| ~~FG coupée avec RT sur Series X sous 20 Go~~ | Évite la VRAM pleine après quelques minutes | `play-nvidia.ps1` l. 1072-1091 | `LEONIDA_FG_WITH_RT` | rapports joueurs RTX 5080 16 Go | absent : **non repris, décision d'Oreo (10/12)** | — |
| Reflex, Reflex + Boost | Latence | `reflex.rs`, `fg.rs` | `LEONIDA_REFLEX=0` (beta), `LEONIDA_FG_REFLEX=boost` | beta 8,5 % plus lente avec Reflex (3090) | déjà là : réglage `reflex`, `LEONIDA_REFLEX_SLEEP` | basse : vérifier le coût |
| Résolution de sortie auto | Prend l'écran du joueur ; 1440p au plus sur 8 Go ; `-Lowest` ramené à la sortie | `host/menu.rs`, `play-nvidia.ps1` (a3cdb047ab) | `LEONIDA_RESOLUTION_AUTO`, `_AUTO_CAP` | 4070 : DLSS Qualité → 2560x1440 OK ; correctif « le jeu ne démarre pas » (écran ≤ 900p) | équivalent partiel : `resolution` (F10, 720p à 2160p) | moyenne ; plafond 8 Go **non repris, décision d'Oreo (10/12)** |
| Résolution dynamique Series X 1080-1440 | Le titre descend jusqu'à 1080 lignes | `leonida-loader/src/hooks.rs` | `LEONIDA_RENDER_SCALE_MIN` (`-Lowest 1080`) | 4060 Ti : 16-18 fps contre 66-68 ms à 1440 fixe | absent | basse |
| Formats d'écran (21:9, 32:9, 16:10, 4:3) | Ultra-large sans bandes | `run.rs`, `compose.rs` (un autre port) | `LEONIDA_OUTPUT_ASPECT` | essai 21:9 3440x1440 : 0 ERROR | équivalent partiel : sortie 3440x1440 (`settings.rs`) | moyenne : vérifier 32:9 et 16:10 |
| Series S en 1440/2160 ; Series X 1080/1440 avec l'interface 4K | Plus de choix de sortie | `run.rs` (#3412, #3504) | `LEONIDA_SERIES_S_OUTPUT` | — | équivalent probable : résolution sur l'une ou l'autre console | basse |
| Éclairage sans RT matériel | Intérieurs pas noirs, pas de points blancs, reflets bornés, pas de disque noir au soleil | `leonida-gpu/src/ambient.rs`, `play-nvidia.ps1` l. 377-400 | `AMBIENT=0.8`, `AMBIENT_MOST=2`, `AMBIENT_AIR=1.5`, `AMBIENT_ALPHA=4`, `REFLECT_MOST=0.5`, `NAN_SCRUB=1` | essais visuels dans la maison de Jason | absent : la nouvelle base exige le RT matériel (`LEONIDA_ALLOW_NO_RT` pour forcer) | moyenne : seulement si on veut les cartes sans DXR 1.1 |
| `REFLECT_MISS`, `REFLECT_LOCAL`, `AMBIENT_COSINE`, `AMBIENT_DEPTH_AWARE` | — | `ambient.rs` | off | « grid » : 1,7 fps ; points blancs dans l'ombre | absent | ne pas remettre : abandonné le 09/12 |
| Masque d'échantillons (fondu des niveaux de détail) | Plantes qui ne clignotent plus | `list.rs` (emplacement 142) | `LEONIDA_SAMPLE_MASK` (allumé) | — | équivalent probable : « quad sample mask » dans `draw.rs` | basse |
| Correctifs d'image d'autres ports (peaux noires, visages, textures en bruit) | — | `watch.rs`, `draw.rs`, `picked.rs`, `texture.rs`, `copyback.rs` | `PAGE_WRITES`, `HEAP_RECHECK_EVERY`, `PICKED_WRITES`, `PARTIAL_WRITTEN`, `PAINTED_EVERY`, `UPLOAD_GUARD`, `COPY_BACK` | README d3d12 | sans objet : liés à la surveillance des pages, que le modèle mémoire de la nouvelle base remplace | ne pas remettre (sauf bug revu en jeu) |
| Présents réguliers | Moins d'à-coups visibles | `host.rs` | `LEONIDA_PRESENT_SMOOTH` (0,9) | coût +3 ms non confirmé au 2e run | équivalent : rythme dans `frame.rs` et `dlssfg.rs` | basse |
| DLSS Ray Reconstruction | — | `rr.rs`, `rr/gbuffer.rs` | `LEONIDA_DLSS_RR` (off, feature `rr`) | 5090 : plus flou, -4 à -6 % | absent | ne pas remettre |
| Ombres « paired » (11 `CS_ShadowRenderTiled*`) | — | `play-nvidia.ps1` `PAIRED_FOR` | — | 5090 : carrés noirs toujours là, aucun gain | absent | ne pas remettre |
| Effets d'écran en option (vignette, profondeur de champ…) | — | idée (05/12) ; `LEONIDA_VIPATCH_NO_VIGNETTE` existait | — | — | vignette en visant et en vitesse : remise (option `no_vignette`, `LEONIDA_NO_VIGNETTE`, `docs/faq.md` §10) ; vignette permanente : remise par la même option (traducteur, `emit/vignette.rs`) ; profondeur de champ : absente (shaders) | basse |

## 4. Performance et mémoire

| Élément | Pour le joueur | Où c'était | Interrupteur (défaut) | Mesure / preuve | Nouvelle base | Priorité |
|---|---|---|---|---|---|---|
| Mémoire event et copies côté carte | Moins de RAM, plus de fps sur 8 Go | `apps/leonida/src/event_*.rs`, `event_memory.rs`, `bufobj/` | `LEONIDA_EVENT_MEMORY=1`, `LEONIDA_WAIT_RESIDENT=0` (beta) | 4070 : 12,6 → 17,95 fps, images > 100 ms 520 → 110 | équivalent : c'est le modèle d'origine de la nouvelle base | ne pas remettre |
| Budget de streaming par défaut | 2 500 Mo sur les cartes ≤ 12 Gio | `event_tables.rs` | `LEONIDA_EVENT_STREAM_BUDGET_MB` | 4070 : 20,4 contre 17,95 fps (n=1) ; 3977 pire | équivalent : `--stream-budget`, réglage `stream_budget`, `pager.rs` | moyenne : vérifier son défaut (1/3 de la VRAM jugé trop bas le 08/12) |
| Mips gardés | — | `mips.rs` | `LEONIDA_KEPT_MIPS_MB` (auto 1/6 sous budget) | gel sans budget | déjà là : `LEONIDA_KEPT_MIPS_MB` | basse |
| Lissage des textures | Moins de grosses saccades au chargement | `draw.rs` | `TEXTURE_STAGE_MS=24`, `TEXTURE_FRAME_MS=8` | images > 100 ms 28 → 10, p99 113 → 84 ms | absent (passes de textures propres à notre ancien modèle) | basse : à refaire seulement si les saccades reviennent |
| `TEXTURE_NO_WAIT`, `ALLOCATOR_TRIM=0` | — | `host.rs` | beta | 130-220 Mo de VRAM en moins ; trim off : +1 à 1,5 fps (4070, 3090) | équivalent : `allocators.rs` (libérés après 256 resets) | ne pas remettre |
| Trous gardés | Le thread qui soumet gagne 2,6 à 4,7 ms | `watch.rs`, `host.rs` | `HOLES_KEPT=all`, `HOLES_LOOK_EVERY=8` | 3 cartes vertes ; VirtualQuery 12 973 → 2 040 par image | à vérifier : `copystat.rs` appelle VirtualQuery hors image | basse |
| Affinité libre des threads du titre | Le jeu utilise tous les cœurs | `leonida-hle/src/modules/kernel.rs` | `TITLE_AFFINITY_FREE=1` | 3090 : +0,53 fps, p99 -4,5 ms | équivalent probable : `leonida-hle/src/modules/placement.rs` (masques non transmis) | basse |
| Plafond de priorité des threads du titre | Les threads du jeu ne passent plus devant le reste du PC | `kernel.rs` | `TITLE_PRIORITY_MAX=0` | 3090 : +1,02 fps sur 18 cycles | porté : `crates/leonida-hle/src/modules/kernel.rs` (`SetThreadPriority`), plafond à « normal » allumé par défaut, `LEONIDA_TITLE_PRIORITY_CAP=0` l'éteint ; les autres plafonds de Mandy (-1, 1, 2) ne sont pas repris ; mesuré sur la nouvelle base, PROVISOIRE (n = 2, A B B A après 2 tours de chauffe, DLSS Qualité, pilote automatique) : 5070 Ti en Max 1440p neutre (sans 25,15, avec 24,85 fps de moyenne, dans le bruit), 4070 portable 8 Go sur un tour de Vice City en 1080p avec RT plus rapide sur les deux paires, +1 à +4 fps (médianes sans 18,2 / 21,4, avec 22,3 / 22,6) ; ancienne base (Boat, AMD 6 cœurs) : plus lent en mouvement | moyenne : côté CPU, ne dépend pas du modèle mémoire |
| `ASYNC_PRELUDES`, `COPY_RANGE_SEARCH`, `REMAP_SKIP_SAME`, `TEXBACK_RANGE_LOCK`, `QUEUE_SUSPEND` | — | `host.rs` et voisins | beta | `ASYNC_PRELUDES` provisoire | sans objet (notre chaîne d'envoi) | ne pas remettre |
| Copies groupées | Moins de travail sur le thread qui soumet | `copy_queue.rs` | `COPY_RUNS_GROUPED` (allumé) | 5090 : +5 % ; 3090 : -1,3 ms | déjà là : c'est le fonctionnement de la nouvelle base | ne pas remettre |
| Listes « fines » | Le décodage des listes se fait sur nos threads | `list/thin.rs` | `LEONIDA_THIN=1` | THIN=0 : -26 % | sans objet (`subrender` dans la nouvelle base) | ne pas remettre |
| Marge VRAM sur petites cartes, budget VRAM choisi | Garde 512 Mo sous le budget sur les cartes de moins de 7,5 Go | `card_budget.rs` | `VRAM_MARGIN_MB` (512), `VRAM_BUDGET_MB` | #3400 ; findings | marge portée : `cardmem.rs` (`LEONIDA_VRAM_MARGIN_MB`, 512 Mo de moins que le budget du système sur les cartes de moins de 9 000 Mo de mémoire dédiée ; Mandy décidait sur le premier budget lu, sous 7 680 Mo, ici c'est la mémoire de la carte qui décide et la marge suit chaque budget du système ; le budget de streaming automatique n'est pas touché, et le panneau F3 garde les chiffres du système) ; budget choisi : équivalent `--card-budget` (`cardmem::ask`) | moyenne |
| Avis « mémoire presque pleine » à l'écran | Prévient avant l'arrêt quand le fichier d'échange est presque plein | `low_commit.rs` | `LEONIDA_LOW_COMMIT_MB=2048` | #3408 | déjà là : `crates/leonida-gpu/src/low_commit.rs`, comme Mandy (2048 Mo, `0` l'éteint), lu une fois par seconde avec la ligne d'images | moyenne |
| Échelle de la mémoire du titre, working set minimum | Options pour les PC qui ont peu de RAM | `console.rs`, `host.rs` | `TITLE_MEMORY_SCALE` (1), `MIN_WORKING_SET_MB` (off) | — | à vérifier : `LEONIDA_TITLE_MEMORY` | basse |
| Fenêtres en BAR, tas jumeau, alias DirectStorage | — | `shadow.rs`, `heap_twin.rs`, `dstorage.rs` | `WINDOWS_BAR_MB`, `HEAP_TWIN`, `DSTORAGE_ALIAS_REFRESH` | tas jumeau : -40 % sur 3090 | sans objet | ne pas remettre |
| Travail de shaders du pilote en arrière-plan coupé (NVIDIA, mode développeur) | — | #3437 | — | findings 04/12 | à vérifier | basse |
| Pas de `thread_local` avec destructeur dans l'exe | Évite l'arrêt `0xC0000409` avant la 1re image | règle d'`AGENTS.md` | — | constaté | à vérifier dans le code repris | moyenne : à contrôler à chaque remise |

## 5. Ray tracing

| Élément | Pour le joueur | Où c'était | Interrupteur (défaut) | Mesure / preuve | Nouvelle base | Priorité |
|---|---|---|---|---|---|---|
| RT matériel sur l'ancien hôte | Ombres et reflets tracés par la carte | `hwrt.rs`, `emit/rayquery.rs`, `play-nvidia.ps1` | `-HardwareRT` (`HW_RT`, `RT_RESOLVE`, `ACTIVATE_RAYS`) | 5090 : 11 programmes sur 13 convertis | équivalent : RT matériel par défaut, DXR 1.1 exigé (`rt.rs`, `LEONIDA_RT_WHOLE`) | ne pas remettre |
| Qualité RT et auto | Choisir la qualité ; auto coupé sur ≤ 8 Go | `host/menu.rs`, `play-nvidia.ps1` l. 865-892, launcher | `LEONIDA_RT_QUALITY` (off ; auto = off sur ≤ 8 Go) | 4070 : 14,8 → 11,4 fps en Medium ; RT Medium = carrés noirs et -18 % (5090) | équivalent partiel : réglages `rt_*` et `lighting_quality` (F10) | moyenne : le défaut « auto ≤ 8 Go » est à reporter |
| Pool des vraies positions (yeux) | Triangle réel au point touché | `hwrt/positions.rs` | `HW_RT_POSITIONS` (off), 128 Mo | 16 Mo utilisés au plus en ville | déjà là : `LEONIDA_RT_POSITIONS_MB` (`rt.rs`) | basse |
| Ombres RT lointaines retirables | Peut-être les carrés noirs du RT Medium | `pipeline.rs` | `DISTANT_RT_SHADOWS=0` | non mesuré | à vérifier | basse |
| `PREFER_HW_RT`, BVH logiciel, `SKIP_RT_SHADOW`, `rt_off_hashes.txt` | — | `run.rs`, `bvh.rs`, `scripts/rt_off_hashes.txt` | off | #3379 | sans objet (RT par défaut) | ne pas remettre (sauf retour des cartes sans RT, voir §3) |
| Correctifs de notre hôte RT | — | `hwrt.rs` | `HWRT_FREED_GATHERED(_SCATTER)`, `READABLE_PROBE`, `HW_RT_REFIT_BUILT`, `HWRT_BLAS_DIRECT` | #334 neutre sur 4070 | sans objet (autre hôte) | ne pas remettre |
| `InstanceFlags` (bits 24..31) lus par 2 programmes | — | règle à écrire (refus 8eacc0cfe3) | — | Tweek, 5090 | à vérifier : `rt.rs` garde les 4 drapeaux D3D12 | basse |

## 6. Menu en jeu F1, entrées, sauvegardes, plantages

| Élément | Pour le joueur | Où c'était | Interrupteur (défaut) | Mesure / preuve | Nouvelle base | Priorité |
|---|---|---|---|---|---|---|
| Menu F1 | Réglages en direct, à la souris et à la manette : 5 pages, préréglage global, résumé, badges fps, conseils DLSS par mode, aide par VRAM | `leonida-menu/`, `leonida-gpu/src/host/menu.rs`, `menu_blur.rs` | `LEONIDA_MENU_*` | — | équivalent : menu F1 (`leonida-hle/src/settings/`, `leonida-game/src/settings.rs`) | moyenne : n'y reporter que les lignes qui manquent (Auto, conseils, aspect) |
| Panneau F3 | Fps, RAM (working set privé), marge RAM + fichier d'échange, upscaler et FG réellement utilisés | `host/panel.rs`, `host/hud.rs` | `LEONIDA_PANEL`, `LEONIDA_FPS_LINE` | règle : RAM = working set privé | équivalent : overlay `LEONIDA_PERF_OVERLAY`, `panel_*` | basse : vérifier la définition de la RAM affichée |
| Menu F4 (trainer) et actions de jeu | Téléportation, véhicules, triches | `host/trainer.rs`, `apps/leonida/src/game_actions*.rs` | `LEONIDA_MENU`, `LEONIDA_GAME_ACTIONS` | — | équivalent partiel : `LEONIDA_TRAINER` (menu d'un trainer externe) | basse |
| Mods Lua | Mods en script (API `leonida` v1) | `crates/leonida-lua`, `mods/*` | `LEONIDA_LUA` (allumé) | — | absent (mods DLL/ASI seulement, `apps/leonida/src/mods.rs`) | basse pour les joueurs, mais l'autopilote en dépend |
| Mod autopilote et banc | Run identique à chaque fois pour mesurer ; le spawn attend le modèle | `mods/autopilot`, `mods/leonida_benchmark`, `mods/gate_driver` | mod livré désactivé | base de tous nos A/B (`runs_4070.md`) | absent | **haute** (équipe) |
| Enregistrement et relecture des manettes | Même partie jouée sans personne aux commandes | `gameinput/tape.rs` | `LEONIDA_INPUT_RECORD`, `_REPLAY` | — | porté (`gameinput/tape.rs`, enveloppe la source de l'hôte par-dessus `LEONIDA_INPUT_SCRIPT`) | moyenne |
| Manette lue chaque milliseconde ; appuis rapides gardés | Moins de latence, plus d'appuis perdus | `gameinput.rs`, `gameinput/hid.rs` | `LEONIDA_PAD_QUICK` (allumé) | — | à vérifier | basse |
| Sauvegarde rendue dès qu'elle est visible | Pas de blocage à la sauvegarde | `xgamesave` (#3644) | — | findings 07/12 | à vérifier | basse |
| Rapports de gel et de plantage | Rapport de gel après 15 s sans image ; rapport de plantage sans octets du jeu ; 3 s d'attente du rapport de perte du device ; journaux Streamline dédoublonnés | `stall.rs`, `crash.rs`, `host.rs` | `STALL_REPORT` (allumé), `REMOVAL_WAIT_MS=3000` | #3416, #3402 | équivalent partiel : `stall.rs`, `crashes.log`, `LEONIDA_STACKS_AT_KILL`, `TITLE_WATCHDOG` | basse |
| Bonne carte sur PC portable | Le device se fait sur la carte haute performance, avec repli | `device.rs` | `LEONIDA_ADAPTER` | changelog 06/12 | déjà là : `EnumAdapterByGpuPreference` haute performance (`host.rs`) | basse : choisir une autre carte reste à vérifier |
| Correctifs du son | XMA sur deux tampons, voix muettes, volume | `leonida-hle/src/modules/audio.rs`, `apu.rs` (#3484) | `LEONIDA_XMA_CARRY` | — | à vérifier (son propre à la nouvelle base) | basse |
| Captures PNG et captures d'écran | — | `capture.rs` | `LEONIDA_CAPTURE` | — | déjà là : `LEONIDA_CAPTURE*` | basse |

## 7. AMD, Linux, runtime Vulkan, outils

| Élément | Pour le joueur | Où c'était | Interrupteur (défaut) | Mesure / preuve | Nouvelle base | Priorité |
|---|---|---|---|---|---|---|
| FSR 4 à la place de l'étirement (AMD) | Image nette sur Radeon | `fsr4.rs`, `scripts/get-amd-fidelityfx.ps1 -Upscaler` | `LEONIDA_UPSCALE=fsr4` (beta, AMD) | jamais testé sur AMD | déjà là : upscaler FSR (FSR 4, sinon 3.1) | basse |
| FSR FG auto sur AMD | FSR 4 sur RDNA 4, FSR 3.1 ailleurs | `fsrfg.rs`, `play-nvidia.ps1` l. 1017 | `LEONIDA_FSR_FRAMEGEN=auto` (beta AMD) | non testé en jeu | déjà là (vérifié) : FSR choisi sans générateur nommé là où DLSS ne génère pas, version la plus récente de la carte, FG 2x proposée par `recommend` sur RDNA 2-4 de 12 Go et plus | ne pas remettre (les 8 Go restent sans FG, choix de la beta) |
| Relais coupé sur AMD | — | `amd_default.rs` (#3403) | `LEONIDA_RELAY` | un autre port : moins de pertes de device | sans objet | ne pas remettre |
| Prépasse du verre cassable écartée (AMD) | Le pilote AMD ne plante plus | `pipeline/make.rs` | `LEONIDA_AMD_GLASS_PREPASS` | trouvaille d'un autre port | déjà là | basse |
| Correctifs AMD repris d'autres ports | Moins de pertes de device sur AMD | `emit/lower.rs`, `descriptor/host.rs` (44da9b81c6) | `RT_STRUCTURE_SLOTS`, `SAMPLER_IN_VIEWS_NULL`, `NULL_UAV_CHANNELS` | revue Enlighted ; pas de carte AMD | déjà là (ils viennent de l'autre port) : `structure_view_address`, `sampler_in_views`, `null_uav_format` | basse |
| AMD Anti-Lag 2.0 | Latence sur AMD | `antilag.rs` | `LEONIDA_ANTILAG2=1` (beta) | findings 06/12 | porté : `crates/leonida-gpu/src/antilag.rs`, appel au début de l'image du titre (`frame.rs`), en opt-in (`LEONIDA_ANTILAG2=1`), seulement sur une carte AMD et hors Wine/Proton, éteint pendant la génération d'images | fait ; allumé par défaut quand un joueur AMD l'aura confirmé |
| Poignées de taille séparées (RX 9070 XT) | Le pilote ne plante plus en compilant | `emit/lower.rs` | `LEONIDA_SEPARATE_SIZE_HANDLES` | README d3d12 | absent | basse |
| Flottants RDNA sur l'hôte | — | — | `LEONIDA_HOST_FLOAT` | — | déjà là | basse |
| Linux | Jouer sous Proton ou VKD3D | `scripts/play-linux.sh`, `docs/linux.md` | — | — | équivalent : release Linux/Proton, `LEONIDA_WINE_NO_SPARSE` | basse |
| Runtime Vulkan (`gta6rt`) | — | `runtime/` | — | — | absent | ne pas remettre : abandonné (OreoFR, 08/12) |
| `make_game.py`, traducteur RDNA2 → SPIR-V, viewer de carte | — | `make_game.py`, `tools/`, `viewer/` | — | — | absent | ne pas remettre dans le runtime (outil à part) |
| Phases A/B dans un run et temps par image | Mesurer deux réglages dans la même partie | `leonida.rs`, `ab.rs` | `LEONIDA_AB`, `LEONIDA_FRAME_TIMES` | base des mesures de findings | `LEONIDA_AB` porté (#3692, builds `diagnostics`, seul `LEONIDA_GUARD_HOT` câblé) ; `LEONIDA_FRAME_TIMES` absent (`CARD_TIMES` déjà là) | **haute** (équipe) |
| Scripts de porte et de comparaison | Portes de 300 s, ABBA, statistiques des présents | `scripts/game-gate.ps1`, `game-abba.ps1`, `ab_cpu.py`, `bench_compare.py`, `present_windows.py`, `indirect_census.py` | — | — | équivalent partiel : `tools/measure/analyze.py`, `tools/frame-report/` ; `ab_cpu.py` porté en `tools/measure/ab_phases.py` (#3692) | moyenne |
| Tracy, PIX, Aftermath, DRED, rejeu de listes | — | `leonida-tracy`, `pix.rs`, `replay/` | `LEONIDA_RECORD*` | — | déjà là | basse |
| Contrôle « aucune donnée du jeu », `switches.md` généré | Règles dures du dépôt | `scripts/check_no_game_data.py`, `tools/d3d12_switches.py`, `tests/test_d3d12_switches.py` | — | CI | contrôle porté (`tools/no-game-data/`, workflow `no-game-data.yml`) ; `switches.md` généré absent | moyenne |

## 8. Scripts, réglages par défaut, notes pour les joueurs

| Élément | Pour le joueur | Où c'était | Interrupteur (défaut) | Mesure / preuve | Nouvelle base | Priorité |
|---|---|---|---|---|---|---|
| `play-nvidia.ps1` | Pose le jeu de réglages, retire les `LEONIDA_*` non voulus, accepte `-More` | `d3d12/scripts/play-nvidia.ps1` (1 581 l.) | — | — | équivalent : `series-s.cmd`, `series-x.cmd`, `launch.ps1`, `.bat` | moyenne : les règles utiles (FG/RT, AMD, résolution) vont dans le launcher ou l'exe |
| Options de `play-d3d12.ps1` | `-SeriesX`, `-Dlss`, `-Lowest`, `-Resolution`, `-HardwareRT`, `-NoFrameGen`, `-FsrFrameGen`, `-Adapter`, `-NoPrecompile` | `scripts/play-d3d12.ps1` | — | — | équivalent partiel : `--console`, `--stream-budget`, `--card-budget`, F10 | basse |
| `beta-defaults.txt` | La beta allume ce qu'on teste | racine, lu par `play-nvidia.ps1` | — | — | absent | moyenne : si on garde un canal beta |
| Build sur le PC du joueur | — | `d3d12/scripts/build-nvidia.ps1` | — | — | sans objet (exe livré) | ne pas remettre |
| Choix de la carte par son nom, note « DLSS sans carte nommée » | Le bon GPU sur les PC à plusieurs cartes | `play-nvidia.ps1` (#2999) | `LEONIDA_ADAPTER` | — | absent (pas de `LEONIDA_ADAPTER`) | moyenne |
| Pas de jeu plafonné, patch 60 fps qui annonce 59 aux scripts | Le monde ne ralentit pas sous 15 fps | `leonida-loader/src/hooks.rs`, `vipatch.rs` | `LEONIDA_SIM_MAX_STEP_MS` | tests de l'exe | absent (à vérifier : la nouvelle base a `frame_rate` et `sync_interval`) | basse |
| Notes aux joueurs | Ce qui change, ce que la beta allume, l'aide en 7 étapes, mémoire Windows | `CHANGELOG.md`, `BETA.md`, page Aide, `docs/windows-memory.md`, `leonida-notes/CHANGELOG_RELEASE_joueurs.md` | — | — | équivalent partiel : `docs/faq.md`, `troubleshooting-and-crashes.md`, `releases.md` | moyenne |
| Crédits du README | Mentions GPL des autres ports | `README.md`, `d3d12/README.md` (Credits, tableau des correctifs) | — | — | à vérifier : le README de la nouvelle base ne crédite que sa source | moyenne : crédits à remettre avec chaque morceau repris |
| Réglages FSR 4 pour les testeurs AMD | — | `BETA.md` | `LEONIDA_FSR4_FLAGS=0x68` | — | à vérifier | basse |

---

## Points de doute

- **Clés de la liste livrée** : comparées (PR B) : 93 614 recettes sur 93 723 ont la clé que la nouvelle base calcule ; les 109 autres sont des doublons : la liste tient ces 109 pipelines deux fois, sous la clé de la nouvelle base et sous celle de Mandy (` depth-bounds-always`), soit les 218 de #3678 ; seul coût, 109 pipelines décrits deux fois par la précompilation, sous le même nom de blob ; les 433 jumeaux masqués sont tous des variantes de pipelines de la liste, mis dans le carnet sous la clé que le jeu leur donne.
- **AMD** : la nouvelle base cite plusieurs correctifs AMD (`LEONIDA_ANTILAG2`, `LOOP_EXIT`, `COMPILER_GUARD`…) comme propres à sa release « AMD test ». Dans son code, seuls `COMPILER_GUARD`, `AMD_GLASS_PREPASS` et les vues nulles ont été trouvés ; Anti-Lag 2 a depuis été porté de Mandy (`antilag.rs`). Ces correctifs sont peut-être sur une autre branche de l'autre port.
- **Cartes sans RT matériel** : la nouvelle base exige DXR 1.1. Faut-il remettre notre éclairage sans RT et le BVH logiciel pour les GTX et les vieilles AMD ? Décision d'OreoFR.
- **Équivalences « probables »** : trouvées par nom, pas lues en détail (biais de mip, affinité via `placement.rs`, masque d'échantillons, upscaler FSR 4). À confirmer en lisant le code.
- **Défauts de la nouvelle base** : non vérifiés pour la limite de FG, le budget de streaming automatique, Reflex et le flou de mouvement.
- **Règles du traducteur** : comparaison une par une non faite. La nouvelle base a son propre traducteur (`emit/by_hash/`).
- **Hors du tag** : le port RT d'un autre port (positions, ombres lointaines, `PREFER_HW_RT`) est dans `avant-fork-0912` d'après `etat_chantiers.md` (beta `edb34e8224` passée dans main). Pour les correctifs d'un autre port « hors F1 » (sauvegardes, IME, `HEAT_HAZE`…), le tag n'a pas été vérifié ligne par ligne.
