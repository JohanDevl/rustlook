# Plan de Rustlook

Suivi des jalons, des décisions et des problèmes ouverts. Mis à jour à chaque jalon. L'état
des fonctionnalités, comparé à Outlook, est dans [ROADMAP.md](ROADMAP.md).

## Statut

| Jalon | Contenu | Statut |
|---|---|---|
| **M0** | Dépôt, étude de rusty-teams, squelette du workspace, CI | **Terminé** (2026-12-16) : dépôt privé créé, CI verte sur Linux, Windows et macOS |
| **M1** | Bridge : moteur web, connexion, détection de session, `rustlook-dev whoami` | macOS : **fait**, `whoami` vérifié sur la vraie session, qui survit au redémarrage du moteur (vérifié à froid). Linux et Windows : moteurs validés en CI (WebView2 et Chromium sous Windows), et **essais réels faits par l'utilisateur** sur ses machines (2026-12-17) |
| **M1.5** | Découverte et documentation des endpoints d'Outlook Web, fixtures anonymisées | **Fait** : lecture et écritures vérifiées sur la vraie boîte (dossiers, liste, message, pièce jointe, recherche, annuaire, brouillon, envoi, déplacement, marquage) |
| **M2** | Sync des dossiers et des messages vers SQLite | **Fait** (macOS vérifié ici, Windows et Linux par l'utilisateur) : sync initiale et incrémentale testées sur fixtures, et essai réel en lecture seule (22 dossiers, 584 messages en cache) |
| **M3** | UI de lecture GPUI, au clavier | **Fait** (macOS vérifié ici, Windows et Linux par l'utilisateur) : dossiers, lecture, lu/non lu, suivi, archiver, supprimer, déplacer, au clavier ; chaque requête prouvée sur la vraie boîte. L'affichage du vrai courrier reste à valider par l'utilisateur |
| **M4** | Recherche locale (FTS5) et serveur | **Fait** (macOS vérifié ici, Windows et Linux par l'utilisateur) : recherche locale avec opérateurs et surlignage, complément serveur fusionné sans doublon, vérifié sur la vraie boîte |
| **M5** | Rédaction : nouveau message, réponses, transfert, brouillons, pièces jointes | **Fait** (macOS vérifié ici, Windows et Linux par l'utilisateur) : pièces jointes par `CreateAttachment` (une par fichier, à l'envoi, sans doublon après un échec), prouvées sur la vraie boîte le 2026-12-17 (`write-check --drafts --attachments --send-to-self --moves` : ajout, pas de doublon, envoi à soi-même reçu avec son fichier). Réponses et transferts créés à partir de l'original côté serveur (décision 37), prouvés sur la vraie boîte le 2026-12-18. Brouillon et envoi prouvés sur la vraie boîte (envoi à soi-même) |
| M6 | Temps réel et notifications (bonus) | **En cours** : notifications, son, nombre de non lus et « Ne pas déranger » faits (décision 43), testés dans la fenêtre de test, à essayer à la main sur les trois OS. Reste le temps réel : le courrier est relevé toutes les 30 s ou 5 min |
| M7 | Calendrier en lecture seule (bonus) | **Construit, essayé sur la vraie boîte** : onglet Calendrier (jour, semaine de travail, semaine), toutes les boîtes ensemble, détail d'un événement, prochain rendez-vous dans la barre d'état (décision 44). Reste à essayer avec deux vrais comptes |
| M8 | Agents IA (bonus) | **Construit, essayé sur la vraie boîte** : serveur MCP local (lecture par dossier ; brouillons, envoi, déplacement, suppression, chacun avec sa permission, tout désactivé par défaut), configuration en un clic de cinq clients, réponse rédigée par Claude Code ou Codex (`w`). Reste à essayer la configuration en un clic dans chacun des cinq clients (décision 39) |
| M9 | Packaging et finitions (bonus) | **En cours** : releases automatiques à chaque push sur `release` qui porte une nouvelle version de `Cargo.toml` : tag `v<version>` créé puis release publiée (`.github/workflows/release.yml`) : `.dmg`/`.zip` de `Rustlook.app` (macOS arm64), `.exe` (Windows x64), AppImage, `.deb`, `.tar.gz` (Linux x64, Ubuntu 22.04), `rustlook-dev` pour chaque OS, sommes SHA-256, notes générées. Chaque push sur `develop`, sauf s'il ne touche que la documentation ou la CI, publie les mêmes fichiers en pré-release `nightly-<date>-<heure>` (UTC). **De v0.1.0 (2026-12-17) à v0.6.1 (2026-12-28), sept versions publiées**, 9 fichiers chacune. Paquet macOS lancé en local (signature ad hoc, icône, bundle) ; fichiers Windows et Linux contrôlés dans leur forme et leur contenu, pas encore lancés sur ces OS. Mises à jour depuis l'application, canaux stable et nightly. Signature Apple prête dans la CI, en attente du certificat (`packaging/macos/SIGNING.md`). Reste : signature Microsoft, `.msi` |

**Essais sur la vraie boîte (macOS, 2026-12-16).** Lecture : `read-check` passe (propriétaire,
22 dossiers, liste, corps, image intégrée, recherche serveur, annuaire, sync). Écritures :
l'utilisateur a lancé lui-même `write-check` avec `--drafts`, puis `--drafts --marks
--moves`, puis `--drafts --marks --moves --send-to-self` ; les quatre familles ont passé,
chaque effet relu dans la boîte. Seuls des brouillons créés par l'outil et adressés à
l'utilisateur ont été touchés ; ils sont aux éléments supprimés. Le premier essai d'envoi a
révélé qu'un brouillon envoyé reste quelques secondes dans Brouillons (l'outil et le moteur
en tiennent compte depuis).

**Essai Linux préparé** : `scripts/linux-trial/run.sh` monte un bureau Linux dans Docker
(Chromium, écran virtuel vu dans le navigateur par noVNC, sur la machine seulement) pour
faire `read-check`, `write-check` et lancer l'application sur une vraie session depuis un
Mac. L'image se construit ; le reste n'a pas encore tourné (essai Linux remis à plus tard
par l'utilisateur).

**Windows et Linux (2026-12-17).** L'utilisateur a fait lui-même, sur ses machines, les
essais réels de Rustlook sur Windows et sur Linux, et les a déclarés réussis. Le détail de
ces essais (sorties de `read-check` et `write-check`, moteur utilisé sous Windows,
distribution Linux) n'a pas été transmis ; le compléter ici quand il le sera. La CI compile,
teste et vérifie les moteurs sur les trois OS à chaque commit.

**Objectif atteint** : M0 à M5 fonctionnent sur Windows, Linux et macOS.

## Ce qui existe

- Workspace Cargo de six crates : `rustlook-bridge`, `rustlook-store`, `rustlook-core`,
  `rustlook-ui` (binaire `rustlook`), `rustlook-mcp`, `rustlook-dev`.
  Sens des dépendances : `ui -> mcp -> core -> (bridge, store)`.
- `rustlook-bridge` :
  - client CDP minimal (`cdp`) sur WebSocket local, ou servi par le moteur lui-même ;
  - moteur Chromium (`engine::chromium`) : détection Chrome, Edge, Chromium, Brave, profil
    isolé, `--remote-debugging-port=0` lu dans `DevToolsActivePort`, fenêtre visible pour la
    connexion puis relancée sans fenêtre (headless), arrêt propre, reprise d'un navigateur laissé par un run planté ;
  - moteur WebView2 (`engine::webview2`, Windows) : fenêtre native sur un thread dédié, CDP
    par l'API native `CallDevToolsProtocolMethod`, aucun port ouvert ;
  - script injecté versionné (`script/rustlook.js`) : `__rustlook.call` fait le `fetch` dans
    la page et ne renvoie que `{status, quelques en-têtes, json}` ;
  - file d'appels (`queue`) : concurrence bornée, backoff exponentiel, respect de
    `Retry-After` sur 429 et 503, une écriture n'est jamais rejouée après un timeout ;
  - `LiveBridge` : état de session (déconnecté, connexion en cours, connecté, expiré),
    affichage et masquage de la fenêtre ; trait `Bridge` et `MockBridge` pour les tests ;
  - refus de toute URL hors d'Outlook Web et des domaines Microsoft qu'il utilise ;
  - filtre de redaction des secrets ; le script de la page efface en plus tout champ dont
    le nom évoque un jeton avant qu'une réponse ne quitte la page ;
  - `engine::session_restore` : la session survit au redémarrage du moteur (décision 16) ;
  - `owa` : `whoami`, dossiers (`FindFolder`), liste des messages (`FindItem`), message
    complet (`GetItem`), pièces jointes, recherche, personnes, photos, fiche d'une personne
    (`personas`), invitations (`meetings`), calendrier, réglages de la boîte (`settings`),
    écritures (`write` : brouillons, réponses, envoi, marques, déplacements, réponses aux
    invitations), enveloppes et erreurs EWS-JSON ;
    fixtures anonymisées dans `fixtures/owa/`.
- `rustlook-store` :
  - SQLite en WAL, migrations versionnées par `user_version` (testées sur base vide, sur
    chaque version précédente et sur une base trop récente) ;
  - schéma : `accounts`, `folders`, `messages`, `attachments`, `outbox`, `events`, `messages_fts`
    (FTS5, `unicode61 remove_diacritics 2`) ;
  - personnes de la boîte (expéditeurs et destinataires, les plus écrits d'abord) pour
    compléter les destinataires hors ligne ; leurs photos (`photos`) ;
  - calendrier (`events`, `event_details`, `event_ranges`), et réunion d'une invitation gardée
    avec son message ;
  - recherche locale : mots par préfixe, sans accents ni casse, opérateurs `from:`, `to:`,
    `subject:`, `has:attachment`, `is:unread`, `is:read`, `is:flagged`, `before:`, `after:`,
    surlignage des correspondances ;
  - actions locales (lu, drapeau, déplacement, suppression) qui tiennent les compteurs des
    dossiers à jour ; purge des corps anciens.
- `rustlook-core` :
  - `html` : nettoyage (ammonia) puis conversion en arbre d'éléments natifs (paragraphes,
    titres, listes, citations, préformaté, tableaux de données, images) ; images distantes
    jamais chargées ici, pixels de suivi retirés ; huit mails types avec arbre attendu ;
  - `source::MailSource` : ce que la sync attend d'une boîte ; `source::Session` : ouvrir
    la connexion et se connecter ; `demo::DemoSource` : boîte en mémoire pour les tests et
    le mode `--demo` ;
  - `compose` : le message en cours d'écriture (`Draft`), réponse, réponse à tous et
    transfert avec citation de l'original, Markdown converti en HTML, lecture des champs
    de destinataires, contrôles avant envoi, pièces jointes avec limite de taille ;
  - `drafts` : brouillon enregistré sur le serveur et reflété dans le cache, envoi,
    abandon, réouverture d'un brouillon tel qu'il a été tapé, complétion des destinataires
    (cache d'abord, annuaire ensuite) ;
  - `attachments` : téléchargement à la demande, fichier gardé sur disque, nom de fichier
    assaini (il vient de l'expéditeur), liste des types que l'OS exécuterait ;
  - `html::highlight` : mots cherchés marqués dans un document ;
  - recherche serveur (`search_server`) : ce que le serveur trouve rejoint le cache ;
  - `owa_source::OwaSource` : la boîte d'Outlook Web à travers le bridge ; n'écrit que ce
    qui lui est permis (décision 17) ;
    seuls les dossiers de courrier sont gardés, les dossiers connus d'abord ;
  - moteur en lecture seule (`MailEngine::read_only`) : toute action est refusée avant de
    toucher le cache ou le serveur ;
  - `engine::MailEngine` : première sync, sync incrémentale, corps à la demande,
    préchargement, purge ;
  - `actions` : actions optimistes avec outbox, rejeu dans l'ordre, attente hors ligne ou
    session expirée, annulation locale si le serveur refuse ;
  - `meetings` : la réunion d'une invitation, et la réponse qu'on y donne (décision 42) ;
  - `calendar` : événements d'une période et détail d'un événement, lus à part du courrier ;
  - `update` : quelle version proposer, contrôle et installation du fichier (décision 35) ;
  - `config` : `config.toml` (thème, langue, navigateur, écritures permises, sync, notifications,
    calendrier, images, mises à jour, MCP, raccourcis) ;
  - dossiers de l'application par OS, journalisation avec redaction.
- `rustlook-ui` (binaire `rustlook`) :
  - `mailboxes` : les boîtes de la fenêtre, celle qui est affichée, ajout et retrait (décision 40) ;
  - `calendar` : l'onglet Calendrier, qui prend la place du courrier (décision 44) ;
  - `meeting` : la carte d'une invitation (décision 42) ; `person` : la fiche d'une personne ;
  - `settings` : la fenêtre Réglages, ceux de Rustlook et ceux de la boîte (décision 36) ;
  - `notifications` et `chime` : nouveau courrier, son, nombre de non lus (décision 43) ;
  - `shell`, `tray` et `instance` : ce qui reste quand la fenêtre est fermée, l'icône système,
    l'instance unique (décision 38) ; `updates` : les mises à jour (décision 35) ;
  - `agent` : la réponse écrite par un agent, et l'annonce de ce que les agents ont changé ;
  - trois panneaux redimensionnables (dossiers, liste virtualisée groupée par date,
    lecture), barre d'état, thème clair ou sombre, anglais et français ;
  - tout au clavier : `j`/`k`, `Entrée`, `g i`, `/`, palette `Ctrl+K`, raccourcis
    modifiables dans `config.toml` ;
  - liste par message ou par conversation (`Maj+G`) : une ligne par conversation du
    dossier, `[` et `]` pour parcourir ses messages, les actions portent alors sur toute la
    conversation dans le dossier ;
  - recherche locale avec opérateurs, mots surlignés, complément serveur quand le cache
    trouve peu ou sur `Entrée` ;
  - images distantes chargées d'office pour les collègues seulement (réglable, décision 34),
    sinon à la demande (`i`) ou pour un expéditeur de confiance (`Maj+I`), par un client HTTP
    minimal (`pictures`) ; images `cid:` du
    message toujours affichées ; pièces jointes ouvertes par l'OS (`p`), jamais exécutées ;
  - panneau de rédaction à la place du panneau de lecture : `c`, `r`, `a`, `f`, `Tab`
    entre les champs, `Ctrl+Entrée` puis confirmation pour envoyer, `Échap` garde le
    brouillon, fichiers par sélecteur ou glisser-déposer ;
  - `rustlook` ouvre la vraie boîte (lecture et écriture, cache sur disque, relève périodique,
    écran de connexion, moteur fermé proprement à la sortie) ; `rustlook --demo` ouvre une
    boîte inventée en mémoire ;
  - tests qui montent la vraie fenêtre et envoient de vraies touches ; feature `driver`
    pour piloter l'application et prendre des captures.
- `rustlook-mcp` (décisions 39 et 41) :
  - serveur MCP sur 127.0.0.1 (`server`, `auth`, `token`) et ses dix outils (`tools`) : boîtes,
    liste, message, conversation, recherche, pièce jointe, brouillon, envoi, déplacement,
    suppression ;
  - `install` : configuration en un clic de Claude Code, Codex CLI, Copilot CLI, VS Code et
    Cursor ;
  - `writer` : la réponse rédigée par Claude Code ou Codex.
- `rustlook-dev` :
  - `paths` : dossiers utilisés ;
  - `engine-check` : vérifie le moteur web de la machine sur une page locale, sans compte ;
  - `signin` : ouvre la fenêtre de connexion et attend la session ;
  - `discover` : journalise la forme des appels d'Outlook Web (URL, actions, noms
    d'en-têtes, structure des payloads), sans aucune valeur ni secret ;
  - `eval` : évalue une expression dans la page connectée et n'affiche que la forme du
    résultat, pour explorer Outlook Web sans en sortir de valeur ;
  - `whoami` : le nom et l'adresse du propriétaire de la boîte ;
  - `call` : rejoue des appels en lecture seule (liste fermée d'actions) et n'affiche que
    la forme des réponses ;
  - `write-check` : essaie les écritures sur un brouillon que l'outil crée lui-même,
    adressé au propriétaire de la boîte, et relit la boîte après chaque étape ; chaque
    famille demande son option (`--drafts`, `--marks`, `--moves`, `--send-to-self`,
    `--attachments`, `--replies`, `--settings`, `--automatic-replies`, `--meetings`), qui vaut accord de l'utilisateur. Lancé les 2026-12-16,
    2026-12-17, 2026-12-18 (`--replies`) et 2026-12-26 (`--settings`) ;
  - `settings-check` : lit les réglages de la boîte et dit lesquels Rustlook comprend, noms et
    types seulement ;
  - `render-page` : écrit la page que la web view montrerait pour un fichier HTML ;
  - `read-check` : lit la vraie boîte comme le fait l'application (propriétaire, dossiers,
    liste de la boîte de réception, calendrier, corps, sync dans un cache jetable) et dit ce qui a
    marché, en nombres seulement, sans rien modifier ; `--no-sign-in` renonce au lieu
    d'ouvrir la fenêtre de connexion.
- CI GitHub Actions : format, clippy, build, tests et `engine-check`. Matrice Linux, Windows
  et macOS à chaque push et sur chaque PR, sauf pour la documentation seule (dépôt public : runners gratuits). Release
  construite et publiée quand une nouvelle version de `Cargo.toml` arrive sur `release`. Circuit : branche → PR vers `develop` → PR de `develop` vers `release`.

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
   schéma.
6. **Dossiers** : dossier de données local de l'OS, nommé `Rustlook` (cache, profil du
   navigateur, logs) ; `RUSTLOOK_HOME` regroupe tout sous une racine pour le développement.

7. **Client CDP maison** sur `tokio-tungstenite` (environ 250 lignes), comme rusty-teams,
   plutôt que `chromiumoxide` : il suffit d'envoyer des commandes et de recevoir des
   événements, et le même canal sert à WebView2 qui n'a pas de WebSocket.
8. **Navigateur caché = Chromium headless** (Linux, macOS ; comme rusty-teams). Visible
   seulement pour la connexion (`--app`), puis relancé en `--headless=new` avec le
   user-agent d'un Chrome normal ; démarrage direct en headless quand une session est
   attendue. Chaque relance garde la session par la marque « crash » (décision sur
   `session_restore`), vérifié par `engine-check` (fenêtre → headless → fenêtre → nouveau
   démarrage headless) et par `read-check` sur la vraie boîte (headless, tout passe).
   macOS le range en « BackgroundOnly » : ni fenêtre ni icône dans le Dock. Le hors écran
   ne marche pas (macOS ramène la fenêtre sur un écran). Sous Windows, la fenêtre hôte de
   WebView2 est simplement masquée.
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

16. **La session survit au redémarrage en marquant le dernier arrêt comme « planté »**
    (moteur Chromium, sur les trois OS). Beaucoup d'organisations interdisent « Rester
    connecté » : la session vit alors dans des cookies de session, que Chromium écrit sur
    disque mais ne relit qu'après un crash ou une restauration de session. Avant chaque
    démarrage, Rustlook écrit `profile.exit_type = "Crashed"` dans les `Preferences` de son
    propre profil, et `--hide-crash-restore-bubble` masque l'offre de restauration.
    Rustlook ne lit ni n'écrit aucun cookie. Écartés : `--restore-last-session` (remplace
    la fenêtre d'app par une fenêtre de navigateur) et la préférence `restore_on_startup`
    (sans effet en mode app).
17. **Écritures ouvertes famille par famille, et seulement une fois prouvées.** Cinq
    familles : marques, déplacements, brouillons, envoi, pièces jointes. Le moteur refuse une action dont
    la famille n'est pas permise, avant de toucher le cache ou le serveur. Sur Outlook Web,
    l'application n'accorde que l'intersection des réglages (`[mailbox] writes`, tout par
    défaut, `[]` pour la lecture seule) et de la liste `PROVEN` du code. Les cinq
    familles y sont depuis les essais `write-check` des 2026-12-16 et 2026-12-17. Seule
    exception : les réponses aux invitations, permises avant leur essai (décision 42).
18. **Windows : WebView2 par défaut, Chromium au choix.** WebView2 perd les cookies de
    session à l'arrêt, quoi qu'on fasse (marque de crash, `--restore-last-session`, attente
    de 40 s avant l'arrêt : trois essais en CI, même résultat). Rendre ces cookies
    persistants depuis Rustlook reviendrait à manipuler des cookies et à contourner un
    choix de l'organisation : écarté. WebView2 reste le moteur par défaut (connexion
    persistante quand l'organisation l'autorise, connexion silencieuse par le compte
    Windows sinon, `AllowSingleSignOnUsingOSPrimaryAccount`). `[engine] kind = "chromium"`
    fait utiliser Edge ou Chrome sous Windows aussi, où la décision 16 s'applique : vérifié
    en CI avec Chrome.
19. **Rédaction en Markdown, converti en HTML à l'enregistrement et à l'envoi.** GPUI édite
    bien du texte brut, pas du texte riche ; le Markdown garde gras, listes et liens au
    clavier, et produit un HTML petit et propre. Le HTML tapé dans un message est envoyé
    comme du texte. Le Markdown d'un brouillon est gardé dans le cache à côté du brouillon,
    pour le rouvrir tel qu'il a été tapé.
20. **Rien ne part sans confirmation.** L'envoi passe par un seul appel du moteur
    (`send_draft`), que seule la boîte de dialogue de confirmation déclenche, sauf si
    l'utilisateur a donné aux agents le droit d'envoyer (décision 39). Un envoi
    échoué laisse le brouillon et n'est jamais rejoué tout seul. Une réponse à une invitation
    se confirme dans sa carte (décision 42).
21. **Le brouillon vit sur le serveur**, dans le dossier Brouillons, comme dans Outlook :
    enregistré 1,5 s après la dernière frappe, les appels en file pour ne jamais créer
    deux brouillons. `Échap` ferme et garde, l'abandon supprime aussi côté serveur.

22. **Images distantes : un client HTTP propre à Rustlook, réduit au minimum.** GPUI n'en
    a pas par défaut. `GET` en `http(s)` seulement, sans cookie, identifiant ni referrer,
    taille et durée bornées, aucune adresse de la machine ou du réseau local. Il ne part que
    pour les images que le réglage de la décision 34 permet, ou que l'utilisateur demande. Le
    seul autre accès réseau hors de la page Outlook Web est la recherche de mises à jour
    (décision 35). Documenté dans `SECURITY.md`.
23. **Une pièce jointe n'est jamais exécutée.** Les types que l'OS lancerait (programmes,
    scripts, installeurs, raccourcis) et les fichiers sans extension sont seulement montrés
    dans leur dossier. Le nom du fichier, fourni par l'expéditeur, est assaini et chaque
    pièce jointe a son propre dossier.
24. **Recherche serveur fusionnée par le cache.** Les messages trouvés par le serveur sont
    ajoutés au cache, dans leur dossier ; la recherche locale est relancée et donne un seul
    résultat fusionné, avec opérateurs et surlignage. Un résultat serveur n'écrase jamais
    un message déjà en cache (il peut porter une action locale en attente).

25. **Recherche serveur par le service de recherche d'Outlook Web**
    (`/searchservice/api/v2/query`), avec la session de la page. `FindItem` avec
    `QueryString` est accepté mais ne rend rien, et refuse plusieurs dossiers à la fois.
    Les identifiants rendus par la recherche sont ceux des listes dans un autre alphabet
    (`-` pour `/`, `_` pour `+`) : Rustlook les reconvertit pour reconnaître les messages
    déjà en cache. Trouvé en essayant sur la vraie boîte.
27. **Destinataires complétés par les suggestions de personnes d'Outlook Web**
    (`/search/api/v1/suggestions`), après les personnes du cache ; seuls le nom et
    l'adresse sont demandés. Vérifié sur la vraie boîte.
26. **Pièces jointes par `GetAttachment`** sur l'origine de la page (contenu en base64 dans
    le JSON), pas par l'hôte de téléchargement d'Outlook Web qui demande un jeton.

28. **Rien n'est supprimé définitivement.** Supprimer déplace vers les éléments supprimés
    (`MoveItem`, ou `DeleteItem` en `MoveToDeletedItems`) ; supprimer un message qui y est
    déjà ne fait rien sur Outlook Web. Vider la corbeille reste l'affaire d'Outlook.
29. **Un brouillon envoyé traîne quelques secondes côté serveur** : le moteur retient les
    brouillons qu'il vient d'envoyer et les ignore dans la sync de Brouillons pendant trois
    minutes, pour qu'ils ne réapparaissent pas comme non envoyés.

30. **Apparence d'Outlook** : barre bleue avec la recherche en haut, barre de commandes,
    couleurs Fluent 2 en clair et en sombre, avatars, liseré bleu des non-lus, message sur
    une carte. Thème dans `rustlook-ui/assets/theme.json`.
31. **Messages dans la web view de l'OS** (macOS, Windows ; remplace en partie la
    décision 11) : HTML gardé avec son style par un second sanitizer, page sans script ni
    réseau (politique de sécurité du contenu), images seulement en `data:` construits par
    Rustlook, liens vers le navigateur. Rendu natif gardé pour Linux, les tests et
    `[general] mail_view = "native"`.
32. **Photos des gens** : `GetPersonaPhoto` d'Outlook Web, lu en binaire par le script de
    la page (version 4, option `binary`, 2 Mo au plus). Gardées dans le cache (table
    `photos`, migration 4), absences comprises, une semaine avant de redemander. Les
    initiales restent pour qui n'a pas de photo.
33. **Images des collègues** : un expéditeur que le serveur dit interne (`MailboxType` =
    `Mailbox`) montre ses images distantes sans demander, comme dans Outlook (logos des
    signatures) ; jamais dans le courrier indésirable ; `[images] remote = "ask"` l'arrête
    (décision 34). Les autres restent bloquées par défaut. La liste d'Outlook Web dit
    `OneOff` pour tous (25 sur 25 vérifiés) : seul `GetItem` le dit (12 `Mailbox` sur 25),
    donc c'est lu avec le corps (colonnes `sender_internal` et `sender_checked_at`,
    migrations 5 et 6) ; les corps déjà en cache sont redemandés une fois à l'ouverture.
34. **Fenêtre Réglages** (`Cmd+,` / `Ctrl+,`, roue dentée de la barre de titre) : images du
    web, thème, conversations, fermeture ; chaque choix est enregistré dans `config.toml` et appliqué
    tout de suite. **Images du web** : `[images] remote = "organization"` par défaut (sûr :
    seuls les collègues chargent les leurs sans demander), `"ask"` ou `"always"` (comme
    Outlook) ; jamais dans le courrier indésirable ; les images jointes au mail
    s'affichent toujours.
35. **Mises à jour depuis l'application** : canal `stable` (les releases, par défaut) ou
    `nightly` (les pré-releases), recherche au démarrage puis toutes les 6 h, installation et
    redémarrage au clic. Jamais de retour à une version plus ancienne, à cause du schéma du
    cache.
36. **Les réglages d'Outlook dans Rustlook** (complète la décision 34). La même fenêtre a
    ceux de Rustlook, enregistrés dans `config.toml` à chaque changement, et ceux de la boîte,
    page par page comme dans Outlook sur le web, lus et enregistrés sur le serveur
    (`owa::settings`). Rien ne part avant « Enregistrer » ; après l'écriture tout est relu, et
    ce que le serveur n'a pas gardé est dit. Les réponses automatiques demandent une
    confirmation.
    - Rustlook suit la densité et les lignes de la liste, le moment où un message est marqué
      comme lu, ce qui s'ouvre après un déplacement, le champ Cci. Les autres disent qu'ils
      n'agissent que dans Outlook sur le web.
    - Ce qui a son propre éditeur (règles, signatures, catégories…) a un lien vers Outlook.
    - Deux familles d'écritures de plus (décision 17) : `settings`, dans `PROVEN` depuis
      l'essai `write-check --settings` du 2026-12-26, et `replies`, **pas encore** : sur
      Outlook Web les réponses automatiques sont en lecture seule.
    - `GetOwaUserConfiguration` donnerait presque tout d'un coup, mais sa réponse porte des
      jetons de téléchargement : jamais demandé.
37. **Réponses et transferts créés à partir de l'original** : `CreateItem` avec
    `ReplyToItem`, `ReplyAllToItem` ou `ForwardItem`, en `SaveOnly` ; le brouillon est ensuite
    modifié et envoyé comme les autres. Rustlook écrit tout le message (destinataires, listes
    vides comprises, et citation) : le serveur n'ajoute personne. La version de l'original est
    relue juste avant, car une simple lecture la change. Les fichiers de l'original suivent un
    transfert et sont affichés, sans pouvoir être retirés. Si Outlook Web refuse (original
    disparu), le texte est gardé dans un nouveau message. Après une panne ou un délai dépassé,
    l'erreur est rendue telle quelle : l'enregistrement suivant peut créer un second
    brouillon, comme pour tout nouveau message. Un transfert
    enregistré sans les fichiers de son original le dit dans le panneau, et l'envoi s'arrête
    une fois pour prévenir. Formes EWS standard, non capturées ; prouvées par
    `write-check --drafts --attachments --send-to-self --replies --moves`, lancé par
    l'utilisateur sur sa boîte (macOS, 2026-12-18) : toutes les étapes ont passé.

38. **Fermer la fenêtre laisse Rustlook actif, une seule instance.** La fenêtre est vraiment
    fermée, sur les trois OS ; `AppState` reste, et une nouvelle fenêtre le reprend (dossier,
    recherche, message ouvert). Un seul mécanisme, testé sans écran, plutôt que cacher la
    fenêtre, ce que Wayland ne permet pas. Elle revient par l'icône système, un second
    lancement ou, sur macOS, le Dock. Sans icône, ou avec `[general] close_to_tray = false`,
    fermer quitte : rien ne doit tourner sans moyen de le retrouver. C'est pourquoi Linux
    passe par `ksni`, qui signale l'absence de zone de notification, et non par `tray-icon`,
    qui la tait. Un message en cours est d'abord enregistré ; si c'est impossible, la fenêtre
    (ou le panneau, avec Échap) reste et le dit, et fermer à nouveau abandonne. **Instance
    unique** : un verrou dans le dossier de données dit qui tourne ; le second lancement
    demande la fenêtre par une socket Unix ou un tube nommé, puis s'arrête. Pendant la
    fermeture du premier, il attend puis prend la suite. Un échec ici n'empêche jamais
    l'application de démarrer. La démo n'est pas concernée.
39. **Agents IA : chaque droit est séparé et désactivé par défaut.** Le serveur MCP vit dans
    l'application (un seul processus par profil de navigateur, décision 15), sur 127.0.0.1,
    avec un jeton gardé dans son propre fichier et une vérification de `Host` et `Origin`.
    Lire se règle dossier par dossier ; enregistrer des brouillons, envoyer, déplacer et
    supprimer ont chacun leur permission, relue à chaque appel et bornée par `[mailbox]`.
    L'envoi ne demande alors plus de confirmation, à la demande de l'utilisateur ; en échange,
    un agent n'envoie que les brouillons qu'il a créés depuis le démarrage et que personne n'a
    ouverts, un par un, sans nouvel essai après un échec. Supprimer s'arrête aux éléments
    supprimés. La fenêtre annonce chaque changement. **Réponse rédigée (`w`)** : l'agent reçoit
    le texte et rend du texte. Vérifié contre une fausse API locale : Claude Code n'a aucun
    outil ; Codex n'a ni shell, ni web, ni serveur MCP, mais garde un outil d'édition de fichiers
    (retenu par son bac à sable en lecture seule) et des sous-agents. Les autres agents ne
    sont pas proposés, faute d'avoir pu vérifier la même chose. Une partie du code vient de
    rusty-teams (MIT, `crates/rustlook-mcp/LICENSE-rusty-teams`).
40. **Plusieurs boîtes dans une fenêtre, une seule affichée à la fois** (choix de
    l'utilisateur, plutôt qu'une boîte commune ou une instance par compte ; comptes
    Microsoft 365 professionnels seulement). Un `AppState` reste une boîte ; `Mailboxes` en
    tient plusieurs, et la fenêtre suit celle qui est affichée. La première boîte garde ses
    fichiers dans le dossier de données : ni migration, ni nouvelle connexion. Les autres sont
    dans `<données>/mailboxes/<n>/` (cache, profil de navigateur, pièces jointes) et ces
    dossiers sont la liste, sans copie dans `config.toml`. Retirer une boîte pose d'abord une
    marque `removed`, puis efface ; ce qui reste part au démarrage suivant. La première ne se
    retire pas : c'est elle qui fait tourner le serveur MCP. **Ne jamais mélanger deux boîtes** : après chaque
    connexion, le propriétaire est comparé à celui du cache. Si c'est quelqu'un d'autre, la
    session est effacée avant toute synchronisation ; une boîte déjà présente n'est pas ajoutée
    deux fois. Sous Windows, la connexion silencieuse par le compte du système ne sert qu'à la
    première. Les réglages sont communs. Les boîtes non affichées sont relevées au rythme de
    l'arrière-plan. Un message en cours est enregistré dans sa boîte avant d'en changer.
41. **Les agents atteignent toutes les boîtes, ou celles que l'utilisateur choisit** (à sa
    demande ; complète la décision 39). Un seul serveur, un seul jeton ; `[mcp] mailboxes` ou
    `all_mailboxes` dit quelles boîtes existent pour les agents. Au départ, la première seule :
    une boîte ajoutée ne s'ouvre pas d'elle-même. Les droits sont communs aux boîtes ouvertes,
    les dossiers se choisissent dans chacune. Chaque cache numérote ses messages à partir de 1 :
    les identifiants donnés aux agents contiennent donc le numéro de la boîte, pour qu'une
    suppression ne touche jamais le message de même numéro d'une autre. Un nouveau message doit
    nommer sa boîte dès qu'il y en a plusieurs ; une réponse part de celle du message. Retirer
    une boîte retire aussi son accès, car son numéro peut resservir.
42. **Invitations : une carte au-dessus du message, et une réponse en deux temps** (à la demande
    de l'utilisateur, d'après Outlook sur le web). La carte dit quand, où, qui organise, ce qui
    est en conflit, et la réponse déjà donnée ; elle montre aussi les réponses reçues, avec
    l'heure proposée, et les annulations.
    - Un bouton (ou `y`, `t`, `n`) prépare la réponse dans la carte : message, e-mail ou non à
      l'organisateur, autre heure. « Suivre » s'y ajoute quand le calendrier dit que la réunion
      s'y prête (`IsFollowableMeeting`). Rien ne part avant « Envoyer la réponse » : c'est la
      confirmation de la décision 20, sans boîte de dialogue de plus. Le formulaire est dans la
      carte parce que la web view recouvre tout ce qui flotterait sur le message.
    - La réponse part tout de suite et ne passe pas par l'outbox, comme un envoi : elle n'est
      jamais rejouée. Après un échec, Rustlook demande de regarder le calendrier.
    - Les détails sont lus à part du corps (`GetItem` avec toutes les propriétés, puis
      `GetCalendarEvent` pour la réunion du calendrier) : s'ils échouent, le message s'ouvre
      quand même. Le cache les garde. `GetItem` ne donne jamais le lieu, même demandé : seul
      `GetCalendarEvent` le dit (vu le 2026-12-27 sur de vraies invitations).
    - Écritures : `RespondToMeetingMessage`, la requête du volet de lecture d'Outlook sur le web,
      lue dans ses scripts publics le 2026-12-27 (ils n'envoient jamais `AcceptItem`), et
      `CreateItem` avec `RemoveItem`. Suivre est une réponse `Tentative` avec `Attendance` et
      `Mode` à 3. Famille `meetings`, dans `PROVEN`
      depuis le 2026-12-27 **avant son essai**, par choix de l'utilisateur : seule exception à
      la décision 17.
    - Le lien pour rejoindre vient de l'expéditeur : seules les pages `https` de Teams, Zoom,
      Google Meet et Webex ont un bouton.
    - Les agents ne peuvent pas répondre aux invitations.
43. **Notifications par GPUI, décidées par le moteur.** GPUI sait déjà afficher une notification
    du système sur les trois OS : aucune dépendance de plus.
    - Le moteur dit ce qui est nouveau (`take_arrivals`) : non lu, dans la boîte de réception,
      reçu après le plus récent message connu (à dix minutes près), et inconnu des autres
      dossiers. Jamais à la première sync. Gardé à part du rapport de sync : une sync qui échoue
      après la boîte de réception ne perd rien.
    - `notifications` vit sans fenêtre et suit toutes les boîtes. Rien quand la boîte de réception
      concernée est affichée au premier plan ; une seule notification au-delà de trois messages ;
      retirée une fois le message lu, sauf sous Linux où le protocole ne le permet pas.
    - Le clic retrouve le message par son identifiant du serveur, car macOS garde les
      notifications d'une exécution à l'autre et le cache peut redonner ses propres numéros. Un
      message en cours d'écriture est d'abord enregistré.
    - Les notifications de GPUI sont muettes : le son est joué par Rustlook (`chime`), et
      désactivé par défaut parce qu'il ne suit pas le mode Ne pas déranger du système.
    - macOS n'affiche de notification que pour l'application lancée depuis son paquet, pas par
      `cargo run`. L'autorisation est demandée au démarrage, sinon la première serait perdue.
    - Une session expirée est signalée une fois : sans elle, plus aucun message n'arriverait.
44. **Calendrier : un onglet, et toutes les boîtes ensemble** (à la demande de l'utilisateur).
    Le courrier montre une boîte à la fois ; un agenda sert à savoir où l'on doit être, quel que
    soit le compte. Chaque boîte a sa couleur, et se masque d'un clic (`[calendar]
    hidden_mailboxes`, par numéro ; retirer une boîte libère son numéro).
    - Lecture seule : aucune écriture nouvelle. On répond depuis l'invitation (décision 42), on
      crée dans Outlook.
    - Les événements sont lus par semaine, du lundi, avec `GetCalendarView` sur le calendrier
      principal, dates demandées en UTC. La semaine en cours et la suivante sont toujours suivies,
      pour le prochain rendez-vous ; les autres quand elles sont affichées, au plus toutes les
      cinq minutes sauf `Ctrl+R`.
    - La lecture vient après la sync du courrier et à part : son échec se dit dans le calendrier
      et ne retient jamais un message. Le cache (`events`, `event_details`, `event_ranges`) garde
      ce qui a été lu, et sait distinguer une semaine vide d'une semaine jamais lue.
    - Les touches du courrier ne font rien tant que le calendrier est affiché : `e` ou `#`
      agiraient sur un message qu'on ne voit pas.
    - Jours et heures de travail, premier jour de la semaine et événements refusés suivent les
      réglages d'Outlook déjà lus par Rustlook.
    - Les agents n'y ont pas accès.

## Problèmes ouverts

- **Windows sans « Rester connecté » ni compte Windows d'entreprise** : avec WebView2,
  la connexion est redemandée à chaque démarrage (décision 18). Le README le dit et donne
  le réglage qui l'évite.
- **Fichiers d'un transfert** : ils suivent le message, mais Rustlook ne sait pas en retirer
  un (`DeleteAttachment` reste à écrire et à prouver).
- **Écriture des réponses automatiques à essayer** avec `rustlook-dev write-check
  --automatic-replies` et l'accord du propriétaire de la boîte. L'essai refuse de démarrer tant
  qu'elles sont activées.
  Ensuite seulement, `replies` passe à `true` dans `PROVEN`.
- **Réponses aux invitations à essayer** avec `rustlook-dev write-check --meetings` et l'accord
  du propriétaire de la boîte. On ne peut pas répondre à sa propre invitation : un autre compte
  doit d'abord en envoyer, avec pour objet « Rustlook write check » suivi de `accept`,
  `tentative`, `follow`, `decline`, `propose`, `silent` ou `remove` (cette dernière ensuite annulée).
  L'essai dit ce qui n'a pas été essayé. `write-check --clean --moves` supprime aussi ces
  invitations : ne pas le lancer avant l'essai. Les réponses sont déjà permises dans
  l'application (décision 42) : si un cas échoue, le corriger ou remettre `meetings` à `false`
  dans `PROVEN`. Un premier lancement, le 2026-12-27, n'a trouvé aucune invitation à essayer.
- **Calendrier à essayer avec deux vrais comptes.** Avec une vraie boîte, il marche
  (essayé par le propriétaire). La fixture `get-calendar-view.json` reste écrite à la main.
- **Une réunion suivie, relue** : aucune n'a encore été vue. Si le serveur ne rend ni
  `Attendance` ni `ResponseMode`, la carte dira « provisoire » à la prochaine ouverture.
- **Marques et déplacements prouvés sur un brouillon de l'outil**, et la suppression sur
  des messages reçus et envoyés : les mêmes requêtes servent aux autres messages, mais
  l'usage réel dans l'application reste à observer.
- **Web view à vérifier à l'œil.** Les captures du pilote GPUI ne la montrent pas : son
  contenu est vérifié par `rustlook-dev render-page` dans un navigateur, sa position par les
  journaux. Reste à confirmer par l'utilisateur dans l'application, en particulier le
  clavier après un clic dans un message.
- **Brouillon écrit ailleurs** : rouvert comme texte brut (mise en forme perdue), et ses
  pièces jointes ne sont pas reprises.
- **Outlook Web redirige vers `outlook.cloud.microsoft`.** Les trois hôtes
  (`outlook.office.com`, `outlook.office365.com`, `outlook.cloud.microsoft`) sont acceptés et
  les appels utilisent des chemins relatifs à l'origine de la page.
- **Tests réels sur Windows et Linux.** Le développement se fait sur macOS. La CI lance le
  vrai moteur de chaque OS sur une page locale (`engine-check`) ; ce qui demande une vraie
  session se vérifie à la main sur Windows et Linux, comme le 2026-12-17, à chaque nouvelle
  écriture.
- **Mise à jour jamais jouée de bout en bout.** Les versions la contiennent depuis v0.3.0 :
  l'essai est possible, d'une version publiée à la suivante. Le remplacement est testé sur des
  fichiers temporaires (avec `ditto` et `codesign` sur macOS). Restent à essayer à la main sur chaque OS : une vraie mise à jour, le
  redémarrage, et le `.deb` par `pkexec`, qui n'a été lancé nulle part.
- **Plusieurs boîtes à essayer avec deux vrais comptes** : ajout, passage de l'une à l'autre,
  redémarrage, retrait, et sous Windows la connexion du second compte. Les tests n'utilisent que
  des boîtes inventées. Chaque boîte a son navigateur (environ 230 Mo mesurés pour une sur macOS).
  `o` ouvre Outlook dans le navigateur de l'utilisateur, sans choisir le compte.
- **Toolchains anciennes sur macOS récent.** Sur la machine de développement, Rust 1.96 et
  antérieur ne chargent plus les proc-macros (éditeur de liens du système trop récent).
  D'où la toolchain épinglée.

- **Icône système à essayer à la main** sur les trois OS : les tests couvrent la fermeture,
  le retour de la fenêtre et le passage de relais entre deux lancements, pas l'icône
  elle-même ni la mise au premier plan.

## Prochaine étape

Ce qui dépend de l'utilisateur :

1. Transmettre le détail des essais Windows et Linux, pour le noter ici.
2. Utiliser l'application sur sa boîte (macOS) et signaler ce qui ne va pas : affichage
   des mails, actions, rédaction, configuration en un clic des clients IA.

Sans attendre :

3. La suite est dans [ROADMAP.md](ROADMAP.md), section « Next » : démarrage avec la
   session, puis temps réel (M6). Le calendrier (M7) reste à essayer avec deux vrais comptes. Une
   release se publie en montant la version de `Cargo.toml`, puis en fusionnant `develop` dans
   `release`.
