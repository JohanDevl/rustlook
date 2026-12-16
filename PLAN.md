# Plan de Rustlook

Suivi des jalons, des décisions et des problèmes ouverts. Mis à jour à chaque jalon.

## Statut

| Jalon | Contenu | Statut |
|---|---|---|
| **M0** | Dépôt, étude de rusty-teams, squelette du workspace, CI | **Terminé** (2026-12-16) : dépôt privé créé, CI verte sur Linux, Windows et macOS |
| **M1** | Bridge : moteur web, connexion, détection de session, `rustlook-dev whoami` | En cours : moteurs validés en CI sur les 3 OS ; première connexion faite ; emprunt de session dans la page écrit et prouvé sur page locale ; `whoami` écrit, **à lancer sur la vraie session** (accord de l'utilisateur attendu) |
| **M1.5** | Découverte et documentation des endpoints d'Outlook Web, fixtures anonymisées | Première capture analysée (démarrage, dossiers, notifications) ; les appels de courrier passent par un web worker : **seconde capture à faire** avec l'outil corrigé |
| **M2** | Sync des dossiers et des messages vers SQLite | Avancé sans attendre : schéma, moteur de sync et actions testés sur une boîte en mémoire ; reste à brancher Outlook Web et l'essai réel |
| **M3** | UI de lecture GPUI, au clavier | Rendu HTML (cœur) fait et testé ; interface à faire |
| **M4** | Recherche locale (FTS5) et serveur | Recherche locale avec opérateurs faite et testée ; reste l'interface et la recherche serveur |
| **M5** | Rédaction : nouveau message, réponses, transfert, brouillons, pièces jointes | À faire |
| M6 | Temps réel et notifications (bonus) | À faire |
| M7 | Calendrier en lecture seule (bonus) | À faire |
| M8 | Serveur MCP (bonus) | À faire |
| M9 | Packaging et finitions (bonus) | À faire |

La suite de M1 et M1.5 demande deux choses à l'utilisateur : son accord pour des appels en
lecture seule sur sa boîte, et une seconde capture. En attendant, le travail porte sur tout
ce qui ne dépend pas d'Outlook Web. Aucun appel n'a été fait sur la vraie boîte par
Rustlook lui-même : seule la capture passive de l'utilisateur a eu lieu.

## Ce qui existe

- Workspace Cargo de six crates : `rustlook-bridge`, `rustlook-store`, `rustlook-core`,
  `rustlook-ui` (binaire `rustlook`), `rustlook-mcp`, `rustlook-dev`.
  Sens des dépendances : `ui -> core -> (bridge, store)` et `mcp -> core`.
- `rustlook-bridge` :
  - client CDP minimal (`cdp`) sur WebSocket local, ou servi par le moteur lui-même ;
  - moteur Chromium (`engine::chromium`) : détection Chrome, Edge, Chromium, Brave, profil
    isolé, `--remote-debugging-port=0` lu dans `DevToolsActivePort`, fenêtre visible pour la
    connexion puis minimisée, arrêt propre, reprise d'un navigateur laissé par un run planté ;
  - moteur WebView2 (`engine::webview2`, Windows) : fenêtre native sur un thread dédié, CDP
    par l'API native `CallDevToolsProtocolMethod`, aucun port ouvert ;
  - script injecté versionné (`script/rustlook.js`) : `__rustlook.call` fait le `fetch` dans
    la page et ne renvoie que `{status, quelques en-têtes, json}` ;
  - file d'appels (`queue`) : concurrence bornée, backoff exponentiel, respect de
    `Retry-After` sur 429 et 503, une écriture n'est jamais rejouée après un timeout ;
  - `LiveBridge` : état de session (déconnecté, connexion en cours, connecté, expiré),
    affichage et masquage de la fenêtre ; trait `Bridge` et `MockBridge` pour les tests ;
  - refus de toute URL hors d'Outlook Web et des domaines Microsoft qu'il utilise ;
  - filtre de redaction des secrets.
- `rustlook-store` :
  - SQLite en WAL, migrations versionnées par `user_version` (testées sur base vide, sur
    chaque version précédente et sur une base trop récente) ;
  - schéma : `accounts`, `folders`, `messages`, `attachments`, `outbox`, `messages_fts`
    (FTS5, `unicode61 remove_diacritics 2`) ;
  - recherche locale : mots par préfixe, sans accents ni casse, opérateurs `from:`, `to:`,
    `subject:`, `has:attachment`, `is:unread`, `is:read`, `is:flagged`, `before:`, `after:`,
    surlignage des correspondances ;
  - actions locales (lu, drapeau, déplacement, suppression) qui tiennent les compteurs des
    dossiers à jour ; purge des corps anciens.
- `rustlook-core` :
  - `html` : nettoyage (ammonia) puis conversion en arbre d'éléments natifs (paragraphes,
    titres, listes, citations, préformaté, tableaux de données, images) ; images distantes
    jamais chargées ici, pixels de suivi retirés ; sept mails types avec arbre attendu ;
  - `source::MailSource` : ce que la sync attend d'une boîte ; `demo::DemoSource` : boîte
    en mémoire pour les tests et le futur mode `--demo` ;
  - `engine::MailEngine` : première sync, sync incrémentale, corps à la demande,
    préchargement, purge ;
  - `actions` : actions optimistes avec outbox, rejeu dans l'ordre, attente hors ligne ou
    session expirée, annulation locale si le serveur refuse ;
  - `config` : `config.toml` (thème, langue, navigateur, sync, notifications, expéditeurs
    de confiance, MCP, raccourcis) ;
  - dossiers de l'application par OS, journalisation avec redaction.
- `rustlook-ui` : fenêtre GPUI vide, pour prouver que la pile graphique compile et s'ouvre.
- `rustlook-dev` :
  - `paths` : dossiers utilisés ;
  - `engine-check` : vérifie le moteur web de la machine sur une page locale, sans compte ;
  - `signin` : ouvre la fenêtre de connexion et attend la session ;
  - `discover` : journalise la forme des appels d'Outlook Web (URL, actions, noms
    d'en-têtes, structure des payloads), sans aucune valeur ni secret ;
  - `eval` : évalue une expression dans la page connectée et n'affiche que la forme du
    résultat, pour explorer Outlook Web sans en sortir de valeur ;
  - `whoami` : à écrire après la première connexion réelle.
- CI GitHub Actions : format, clippy, build, tests et `engine-check`. Matrice Linux, Windows
  et macOS sur `main` et sur les PR, Linux seul sur les autres branches. Build release sur
  les tags.

## Décisions

Une ligne par décision. Le détail (contexte, options, conséquences) est dans des notes de
travail locales, non versionnées.

1. **Aucun jeton côté Rust.** Tous les appels passent par un `fetch` exécuté dans la page
   Outlook Web. rusty-teams emprunte les jetons de la page pour appeler depuis Rust : Rustlook
   ne le fait pas.
2. **Pile UI : `gpui-kit` 1.x**, une seule dépendance qui apporte GPUI 0.3 (crate officielle),
   `gpui-base` et `gpui-component` (liste virtualisée, panneaux redimensionnables, champs de
   saisie). C'est aussi la pile de rusty-teams.
3. **Toolchain épinglée : Rust 1.100.1** dans `rust-toolchain.toml`, identique en local et en
   CI. La MSRV annoncée est 1.100, seule version testée.
4. **Redaction en deux étages** : `rustlook_bridge::redact` pour tout texte qui sort du bridge
   (erreurs, journal de découverte) et un writer `tracing` dans `rustlook-core` qui filtre
   chaque ligne de log.
5. **Stockage : `rusqlite` avec SQLite embarqué**, WAL, une migration SQL par version de
   schéma. Le schéma métier arrive avec M2, après la découverte des endpoints.
6. **Dossiers** : dossier de données local de l'OS, nommé `Rustlook` (cache, profil du
   navigateur, logs) ; `RUSTLOOK_HOME` regroupe tout sous une racine pour le développement.

7. **Client CDP maison** sur `tokio-tungstenite` (environ 250 lignes), comme rusty-teams,
   plutôt que `chromiumoxide` : il suffit d'envoyer des commandes et de recevoir des
   événements, et le même canal sert à WebView2 qui n'a pas de WebSocket.
8. **Fenêtre cachée = fenêtre minimisée** (Linux, macOS), via `Browser.setWindowBounds`.
   Testé sur macOS : la page reste réactive avec les options anti-throttling. Le hors écran
   ne marche pas (macOS ramène la fenêtre sur un écran) et le headless est exclu pour la
   connexion. Sous Windows, la fenêtre hôte de WebView2 est simplement masquée.
9. **Emprunt de session dans la page.** Outlook Web authentifie ses appels par un en-tête
   `Authorization` (jeton MSAL), sans cookie « canary ». Le script injecté observe les
   appels que la page fait elle-même à `/owa/service.svc`, garde huit en-têtes de session
   dans une fermeture, et les repose sur les appels de Rustlook marqués `with_session`,
   uniquement vers l'origine de la page. Rien n'est renvoyé à Rust, ni loggé, ni stocké.
   Une page compte comme connectée dès qu'elle a fait un tel appel. Le moteur démarre sur
   une page vide pour que le script soit en place avant Outlook Web.
10. **Le journal de découverte ne contient que des formes** : noms de clés et types. Les
    valeurs ne touchent jamais le disque, sauf quelques constantes de protocole (`__type`,
    `Action`, `BaseShape`…).
11. **Rendu des mails : arbre d'éléments natifs**, pas de WebView ni de moteur HTML embarqué.
    Le HTML est nettoyé puis réduit à quelques éléments que GPUI dessine. Limites : pas de
    couleurs ni de polices du mail, colonnes linéarisées. Repli prévu : « Ouvrir dans
    Outlook Web ».
12. **Sync** : N derniers messages à la première sync, puis page par page jusqu'à une page
    sans nouveauté ; seuls la boîte de réception et les dossiers dont les compteurs ont
    bougé sont relus. Un vrai delta sera utilisé si Outlook Web en offre un.
13. **Actions optimistes par outbox** : effet immédiat dans le cache, rejeu dans l'ordre,
    attente sans perte hors ligne ou session expirée, annulation locale en cas de refus.
    Pas de sync tant que des actions attendent.
14. **Cœur indépendant d'Outlook Web** : `rustlook-core` ne connaît que le trait
    `MailSource`. Une boîte en mémoire (`DemoSource`) sert aux tests et au mode démo.
15. **Un seul processus par profil de navigateur**, garanti par un verrou de fichier dans
    le profil : un second Rustlook prendrait la main sur le navigateur du premier et le
    fermerait en sortant. Le verrou tombe avec son processus, même après un crash.

## Problèmes ouverts

- **Les appels de courrier d'Outlook Web passent par un web worker.** La première capture
  (page seule) montre le démarrage, les dossiers et les notifications, mais ni la liste des
  messages, ni la lecture, ni l'envoi. `discover` suit maintenant les workers ; il faut
  refaire une capture.
- **Adresse de messagerie pour `whoami`.** `GetAccountInformation` (observé) donne le nom
  mais pas l'adresse. `whoami` essaie d'abord `GET /api/beta/me` (API REST de la même
  origine, non observé) ; à vérifier sur la session réelle.
- **Charge utile de `service.svc`.** Outlook Web la met le plus souvent dans l'en-tête
  `X-OWA-UrlPostData` ; Rustlook l'envoie dans le corps, comme Outlook Web le fait pour les
  grosses requêtes. À vérifier.
- **Outlook Web redirige vers `outlook.cloud.microsoft`.** Les trois hôtes
  (`outlook.office.com`, `outlook.office365.com`, `outlook.cloud.microsoft`) sont acceptés et
  les appels utilisent des chemins relatifs à l'origine de la page.
- **Tests réels sur Windows et Linux.** Le développement se fait sur macOS. La CI lance le
  vrai moteur de chaque OS sur une page locale (`engine-check`), mais les critères qui
  demandent une vraie session (`whoami`) devront être vérifiés à la main sur Windows et Linux.
- **Icône Chrome dans le Dock (macOS)** pendant que Rustlook tourne, avec la fenêtre
  minimisée. Amélioration possible plus tard : relancer sans fenêtre une fois connecté.
- **Toolchains anciennes sur macOS récent.** Sur la machine de développement, Rust 1.96 et
  antérieur ne chargent plus les proc-macros (éditeur de liens du système trop récent).
  D'où la toolchain épinglée.

## Prochaine étape

Avec l'accord de l'utilisateur pour la lecture seule :

1. Lancer `rustlook-dev whoami` sur la session réelle ; ajuster l'appel si besoin ; le
   vérifier ensuite sur Windows et Linux. M1 est alors terminé.
2. Seconde capture `rustlook-dev discover` (workers suivis) : liste, lecture, recherche,
   brouillon, envoi, déplacement, marquage. Compléter la documentation et les fixtures,
   puis écrire l'implémentation de `MailSource` qui passe par le bridge (M1.5, M2).

Sans attendre :

3. M3 : interface GPUI à trois panneaux sur le mode démo (dossiers, liste virtualisée,
   lecture), navigation au clavier, palette de commandes.
4. M4 : champ de recherche branché sur la recherche locale.
