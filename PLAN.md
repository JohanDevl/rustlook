# Plan de Rustlook

Suivi des jalons, des décisions et des problèmes ouverts. Mis à jour à chaque jalon.

## Statut

| Jalon | Contenu | Statut |
|---|---|---|
| **M0** | Dépôt, étude de rusty-teams, squelette du workspace, CI | **Terminé** (2026-12-16) : dépôt privé créé, CI verte sur Linux, Windows et macOS |
| **M1** | Bridge : moteur web, connexion, détection de session, `rustlook-dev whoami` | macOS : **fait**, `whoami` vérifié sur la vraie session, qui survit au redémarrage du moteur (vérifié à froid). Linux et Windows : moteurs validés en CI (WebView2 et Chromium sous Windows) ; `whoami` sur une vraie session **à faire à la main** sur ces deux OS |
| **M1.5** | Découverte et documentation des endpoints d'Outlook Web, fixtures anonymisées | Lecture **vérifiée sur la vraie boîte** : dossiers, liste, message complet, pièce jointe, recherche serveur, annuaire. Écritures documentées (brouillon, envoi, déplacement, marquage), **jamais exécutées** |
| **M2** | Sync des dossiers et des messages vers SQLite | **Fait sur macOS** : sync initiale et incrémentale testées sur fixtures, et essai réel en lecture seule (22 dossiers, 584 messages en cache, rien de modifié) |
| **M3** | UI de lecture GPUI, au clavier | Lecture faite : la vraie boîte s'ouvre dans l'application (données vérifiées dans le cache ; **à regarder par l'utilisateur**, je ne prends pas de capture de son courrier). Marquer lu, archiver, supprimer, déplacer : faits sur la boîte de démonstration, **fermés sur la vraie boîte** en attendant l'accord |
| **M4** | Recherche locale (FTS5) et serveur | **Fait** : recherche locale avec opérateurs et surlignage, complément serveur fusionné sans doublon, vérifié sur la vraie boîte (6 messages sur 6 retrouvés sous leur identifiant de liste) |
| **M5** | Rédaction : nouveau message, réponses, transfert, brouillons, pièces jointes | Fait et testé sur la boîte de démonstration (panneau de rédaction, Markdown, complétion des destinataires, brouillon enregistré tout seul, confirmation avant envoi). **Reste à brancher sur Outlook Web**, écriture par écriture, avec l'accord de l'utilisateur |
| M6 | Temps réel et notifications (bonus) | À faire |
| M7 | Calendrier en lecture seule (bonus) | À faire |
| M8 | Serveur MCP (bonus) | À faire |
| M9 | Packaging et finitions (bonus) | À faire |

L'utilisateur a donné son accord pour des appels en **lecture seule** sur sa boîte. Rustlook
n'y a fait que des lectures (propriétaire, dossiers, listes, messages, une pièce jointe,
recherches) et n'en a affiché que des nombres et des formes. L'application ouvre la vraie
boîte en lecture seule : aucune action ne part vers le serveur, et lire un message ne le
marque pas comme lu. Toute écriture (envoi, déplacement, marquage) attend un accord
explicite.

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
  - filtre de redaction des secrets ; le script de la page efface en plus tout champ dont
    le nom évoque un jeton avant qu'une réponse ne quitte la page ;
  - `engine::session_restore` : la session survit au redémarrage du moteur (décision 16) ;
  - `owa` : `whoami`, dossiers (`FindFolder`), liste des messages (`FindItem`), message
    complet (`GetItem`), enveloppes et erreurs EWS-JSON ; fixtures anonymisées dans
    `fixtures/owa/`.
- `rustlook-store` :
  - SQLite en WAL, migrations versionnées par `user_version` (testées sur base vide, sur
    chaque version précédente et sur une base trop récente) ;
  - schéma : `accounts`, `folders`, `messages`, `attachments`, `outbox`, `messages_fts`
    (FTS5, `unicode61 remove_diacritics 2`) ;
  - personnes de la boîte (expéditeurs et destinataires, les plus écrits d'abord) pour
    compléter les destinataires hors ligne ;
  - recherche locale : mots par préfixe, sans accents ni casse, opérateurs `from:`, `to:`,
    `subject:`, `has:attachment`, `is:unread`, `is:read`, `is:flagged`, `before:`, `after:`,
    surlignage des correspondances ;
  - actions locales (lu, drapeau, déplacement, suppression) qui tiennent les compteurs des
    dossiers à jour ; purge des corps anciens.
- `rustlook-core` :
  - `html` : nettoyage (ammonia) puis conversion en arbre d'éléments natifs (paragraphes,
    titres, listes, citations, préformaté, tableaux de données, images) ; images distantes
    jamais chargées ici, pixels de suivi retirés ; sept mails types avec arbre attendu ;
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
  - `owa_source::OwaSource` : la boîte d'Outlook Web à travers le bridge, en lecture ;
    seuls les dossiers de courrier sont gardés, les dossiers connus d'abord ;
  - moteur en lecture seule (`MailEngine::read_only`) : toute action est refusée avant de
    toucher le cache ou le serveur ;
  - `engine::MailEngine` : première sync, sync incrémentale, corps à la demande,
    préchargement, purge ;
  - `actions` : actions optimistes avec outbox, rejeu dans l'ordre, attente hors ligne ou
    session expirée, annulation locale si le serveur refuse ;
  - `config` : `config.toml` (thème, langue, navigateur, sync, notifications, expéditeurs
    de confiance, MCP, raccourcis) ;
  - dossiers de l'application par OS, journalisation avec redaction.
- `rustlook-ui` (binaire `rustlook`) :
  - trois panneaux redimensionnables (dossiers, liste virtualisée groupée par date,
    lecture), barre d'état, thème clair ou sombre, anglais et français ;
  - tout au clavier : `j`/`k`, `Entrée`, `g i`, `/`, palette `Ctrl+K`, raccourcis
    modifiables dans `config.toml` ;
  - liste par message ou par conversation (`Maj+G`) : une ligne par conversation du
    dossier, `[` et `]` pour parcourir ses messages, les actions portent alors sur toute la
    conversation dans le dossier ;
  - recherche locale avec opérateurs, mots surlignés, complément serveur quand le cache
    trouve peu ou sur `Entrée` ;
  - images distantes bloquées par défaut, chargées à la demande (`i`) ou pour un expéditeur
    de confiance (`Maj+I`) par un client HTTP minimal (`pictures`) ; images `cid:` du
    message toujours affichées ; pièces jointes ouvertes par l'OS (`p`), jamais exécutées ;
  - panneau de rédaction à la place du panneau de lecture : `c`, `r`, `a`, `f`, `Tab`
    entre les champs, `Ctrl+Entrée` puis confirmation pour envoyer, `Échap` garde le
    brouillon, fichiers par sélecteur ou glisser-déposer ;
  - `rustlook` ouvre la vraie boîte (lecture seule, cache sur disque, relève périodique,
    écran de connexion, moteur fermé proprement à la sortie) ; `rustlook --demo` ouvre une
    boîte inventée en mémoire ;
  - tests qui montent la vraie fenêtre et envoient de vraies touches ; feature `driver`
    pour piloter l'application et prendre des captures.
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
    famille demande son option (`--drafts`, `--marks`, `--moves`, `--send-to-self`), qui
    vaut accord de l'utilisateur. **Jamais lancé à ce jour** ;
  - `read-check` : lit la vraie boîte comme le fait l'application (propriétaire, dossiers,
    liste de la boîte de réception, corps, sync dans un cache jetable) et dit ce qui a
    marché, en nombres seulement, sans rien modifier ; `--no-sign-in` renonce au lieu
    d'ouvrir la fenêtre de connexion.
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

16. **La session survit au redémarrage en marquant le dernier arrêt comme « planté »**
    (moteur Chromium, sur les trois OS). Beaucoup d'organisations interdisent « Rester
    connecté » : la session vit alors dans des cookies de session, que Chromium écrit sur
    disque mais ne relit qu'après un crash ou une restauration de session. Avant chaque
    démarrage, Rustlook écrit `profile.exit_type = "Crashed"` dans les `Preferences` de son
    propre profil, et `--hide-crash-restore-bubble` masque l'offre de restauration.
    Rustlook ne lit ni n'écrit aucun cookie. Écartés : `--restore-last-session` (remplace
    la fenêtre d'app par une fenêtre de navigateur) et la préférence `restore_on_startup`
    (sans effet en mode app).
17. **Écritures ouvertes famille par famille, et seulement une fois prouvées.** Quatre
    familles : marques, déplacements, brouillons, envoi. Le moteur refuse une action dont
    la famille n'est pas permise, avant de toucher le cache ou le serveur. Sur Outlook Web,
    l'application n'accorde que l'intersection de ce que demandent les réglages
    (`[mailbox] writes`) et de la liste `PROVEN` du code, vide tant qu'aucun essai
    `write-check` n'a réussi sur une vraie boîte avec l'accord de son propriétaire. Une
    famille entre dans `PROVEN` dans le commit qui consigne son essai.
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
    (`send_draft`), que seule la boîte de dialogue de confirmation déclenche. Un envoi
    échoué laisse le brouillon et n'est jamais rejoué tout seul.
21. **Le brouillon vit sur le serveur**, dans le dossier Brouillons, comme dans Outlook :
    enregistré 1,5 s après la dernière frappe, les appels en file pour ne jamais créer
    deux brouillons. `Échap` ferme et garde, l'abandon supprime aussi côté serveur.

22. **Images distantes : un client HTTP propre à Rustlook, réduit au minimum.** GPUI n'en
    a pas par défaut. `GET` en `http(s)` seulement, sans cookie, identifiant ni referrer,
    taille et durée bornées, aucune adresse de la machine ou du réseau local. C'est le seul
    accès réseau hors de la page Outlook Web, et il ne part que si l'utilisateur a demandé
    les images. Documenté dans `SECURITY.md`.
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

## Problèmes ouverts

- **Windows sans « Rester connecté » ni compte Windows d'entreprise** : avec WebView2,
  la connexion est redemandée à chaque démarrage (décision 18). Le README le dit et donne
  le réglage qui l'évite.
- **Écritures sur Outlook Web** : écrites et testées sur des réponses simulées, fermées
  par défaut, **jamais exécutées sur une vraie boîte**. Brouillon et envoi suivent les
  formes capturées (`CreateItem`, `UpdateItem`) ; marques, déplacements et suppressions
  sont des opérations EWS par message, non observées dans Outlook Web. L'envoi de pièces
  jointes (`CreateAttachment`) et la recherche d'annuaire ne sont pas écrits : un
  brouillon avec fichier est refusé plutôt qu'envoyé sans.
- **Brouillon écrit ailleurs** : rouvert comme texte brut (mise en forme perdue), et ses
  pièces jointes ne sont pas reprises.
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

Ce qui dépend de l'utilisateur :

1. Regarder sa boîte dans l'application (`cargo run -p rustlook-ui`) et dire ce qui ne va
   pas à l'écran : je vérifie les données, pas l'affichage de son courrier.
2. Accord explicite, famille par famille, pour essayer les écritures sur Outlook Web avec
   `rustlook-dev write-check` (il ne touche qu'un brouillon qu'il crée lui-même) :
   `--drafts`, puis `--marks`, `--moves`, `--send-to-self`. C'est ce qui reste pour finir
   M3 et M5 sur la vraie boîte.
3. `whoami`, `read-check` et l'application sur de vraies machines Windows et Linux.

Sans attendre :

4. Envoi des pièces jointes (`CreateAttachment`), à écrire puis à essayer avec les
   brouillons.
