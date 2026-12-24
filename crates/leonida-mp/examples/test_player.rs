//! A pretend player for the multiplayer: joins a host by its address, as a second game would, so
//! one PC can check that the other player's character, car, shots and messages arrive.
//!
//! ```text
//! cargo run -p leonida-mp --example test_player -- --invite 127.0.0.1:7788#4HTQ-XB7P --name Testeur
//! cargo run -p leonida-mp --example test_player -- --heberge 4HTQ-XB7P
//! cargo run -p leonida-mp --example test_player -- --self-test
//! ```
//!
//! It follows `leonida-coop`'s direct join (`join_lobby`): it shows the invitation at the host's door
//! (`leonida-invite`), then a HELLO from its own UDP port and 160-byte states; no account or version
//! exchange but the protocol byte of each packet. Without an invitation it joins as an older game
//! does, which a host of today turns away. The invitation is not in what it prints.
//! Only 127.0.0.1 and private IPv4 addresses are accepted. Its texts are French, like its options.

#[path = "test_player/brawl.rs"]
mod brawl;
#[path = "test_player/burning.rs"]
mod burning;
#[path = "test_player/carry.rs"]
mod carry;
#[path = "test_player/crowd.rs"]
mod crowd;
#[path = "test_player/doors.rs"]
mod doors;
#[path = "test_player/dress.rs"]
mod dress;
#[path = "test_player/hosts.rs"]
mod hosts;
#[path = "test_player/jumps.rs"]
mod jumps;
#[path = "test_player/leaves.rs"]
mod leaves;
#[path = "test_player/line.rs"]
mod line;
#[path = "test_player/player.rs"]
mod player;
#[path = "test_player/race.rs"]
mod race;
#[path = "test_player/ride.rs"]
mod ride;
#[path = "test_player/self_test.rs"]
mod self_test;
#[path = "test_player/share.rs"]
mod share;
#[path = "test_player/sim_host.rs"]
mod sim_host;
#[path = "test_player/ram.rs"]
mod ram;
#[path = "test_player/far_off.rs"]
mod far_off;
#[path = "test_player/skid.rs"]
mod skid;
#[path = "test_player/spoken.rs"]
mod spoken;
#[path = "test_player/streets.rs"]
mod streets;
#[path = "test_player/tape.rs"]
mod tape;
#[path = "test_player/throws.rs"]
mod throws;
#[path = "test_player/visit.rs"]
mod visit;
#[path = "test_player/wears.rs"]
mod wears;

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime};

use hosts::Hosting;
use leonida_invite::{Found, Secret};
use leonida_mp::{DEFAULT_COOP_PORT, truncate_utf8_bytes};
use line::Quality;
use player::Player;

/// Between two states of a player: 30 a second.
const STATE_INTERVAL: Duration = Duration::from_millis(33);
/// A host is met within this, as a rule; the scenarios are as long as they are for that.
const MEETS_WITHIN: Duration = Duration::from_secs(1);
/// The host's lobby holds eight, itself included.
const MAX_PLAYERS: usize = 7;
/// What the state packet keeps of a name.
const MAX_NAME_BYTES: usize = 12;
/// The driver's place included.
const PLACES: u8 = 4;
const MAX_PLACES: u8 = 16;
/// Another than the game's own, which may host on this PC too.
const HOSTING_PORT: u16 = 7790;

const USAGE: &str = "\
Faux joueur de test pour le multijoueur.

  test_player --invite INVITATION [options]    rejoint un hôte avec l'invitation qu'il copie dans F1,
                                               entière (127.0.0.1:7788#4HTQ-XB7P)
  test_player --to ADRESSE[:PORT] [options]    la même chose avec --invite 4HTQ-XB7P à part ; sans
                                               --invite, comme un jeu plus ancien : l'hôte refuse
                                               (port 7788 par défaut)
  test_player --heberge SECRET [options]       ouvre une partie que le VRAI JEU rejoint, pour voir ce que voit
                                               un invité : dans le jeu, online join:127.0.0.1:7790#SECRET
                                               (SECRET : huit lettres au choix comme 4HTQ-XB7P, ou « neuf »).
                                               L'hôte attend que le jeu dise où il est, puis joue à côté de
                                               lui, un tour de 60 s recommencé : 0 debout, 3 marche, 9 court,
                                               14 s'arrête, 15 repart, 16 s'arrête, 18 va à SA voiture, 22 y
                                               monte, 24 roule, 37 freine, 41 descend, 44 vise, 46 tire à 3 m
                                               de l'invité, 51 saute, 54 marche. Autour : 4 voitures qui roulent,
                                               3 garées. Sa voiture
                                               s'arrête à 6 m de l'invité. Chaque chose est dite avec son heure.
    --port N          port de cette partie (7790)
    --images N        images par seconde du faux hôte : autant de positions envoyées (28)
    --passants 0xCLE  six passants de ce modèle, par sa clé de 64 bits
    --avion 0xCLE     à 800 m à l'est, un appareil décolle vers le nord toutes les 90 s (roule 18 s, puis
                      monte, et penche de 25° d'un côté puis de l'autre en 12 s) : ce modèle, sinon un
                      hélicoptère
    --garees N        N voitures garées de plus en cercles, de 45 m à 90 m, rouges, vertes et bleues
                      (0 ; 150 au plus) ; la première, à 45 m à l'est, est sur le toit 10 s sur 20
    --bagarre         avec --passants : le premier passant tombe à 5 s de chaque demi-minute et se relève à
                      8 s, le deuxième meurt à 15 s ; les coups de l'invité et ce qu'il fait aux passants
                      sont dits
    --porte           avec --passants : l'hôte a le troisième passant dans les bras de 3 s à 12 s de chaque
                      demi-minute
    --feu             de 10 s à 20 s de chaque demi-minute, deux passants et une des voitures garées brûlent
    --scenario rue    au lieu de tout cela, une rue pleine comme un vrai soir : des voitures qui font le tour de
                      leur pâté de maisons, à 5 à 20 m/s, avec leurs virages, arrêts et freinages, chacune avec
                      son conducteur et une sur trois avec des passagers ; des voitures garées, des passants, 3
                      avions ou hélicoptères, 5 bateaux ; des choses partent et d'autres arrivent sans arrêt. Tout
                      est dit à chaque image, comme le vrai hôte. L'invité doit être sur du plat bien dégagé
      --modeles FICHIER    obligatoire : un modèle par ligne, « voiture 0xCLE », « personne 0xCLE »,
                           « avion 0xCLE » ou « bateau 0xCLE » (# : remarque)
      --voitures N         voitures qui roulent (120 ; 400 au plus)
      --passants N         passants (100 ; 400 au plus)
      --garees N           voitures garées (120 ; 300 au plus)
      --va-et-vient N      voitures remplacées par seconde, et presque autant de passants (5 ; 0 : aucune)
      --gel                l'hôte se fige 0,3 s toutes les 4 s
      --s-eloigne N        l'hôte, en voiture, reste 20 s à 50 m de l'invité, part à N km/h jusqu'à 800 m (10 à
                           250), y reste 20 s, revient, et recommence. Sa rue le suit : voitures jusqu'à 300 m de
                           lui, passants jusqu'à 150 m. Comme chez un vrai hôte, l'invité a cette rue jusqu'à
                           235 m quand l'hôte part, et dès 200 m quand il revient ; si son jeu a
                           LEONIDA_ONLINE_TWO_STREETS=1, jusqu'à 600 m et 8 s de plus, et dès 560 m. Chaque
                           changement est dit ici, et dans le journal du jeu avec ce qui est apparu ou a disparu
                           et à combien de mètres (« change of street »)
    --sauts N         l'hôte est à 800 m de l'invité, dans une rue pleine (60 voitures avec conducteur, 40
                      passants), et l'appelle à lui par le message du menu (« Amener tout le monde ici ») ; il
                      reste à côté de lui, s'en va d'où il venait, et recommence : N appels (500 au plus).
                      Séparés, l'invité a ses propres rues. Chaque saut est dit : appelé, arrivé, pas venu,
                      plus rien de lui depuis 4 s. --seconds ne compte pas. Code 0 si l'invité est
                      venu chaque fois et parle encore
    --vers X,Y,Z      l'autre endroit des sauts ; sans lui, 800 m au nord, puis à l'est, au sud et à
                      l'ouest si l'invité n'y arrive pas (de l'eau, un toit)
    --separes N       secondes séparés avant chaque appel (20)
    --ensemble N      secondes côte à côte après (25)
    --rejoue FICHIER  redit la rue d'un vrai hôte, enregistrée avec --enregistre, aux mêmes instants et en boucle
                      (4 s de rue vide entre deux tours). L'endroit où l'invité doit être est dit au début ; l'hôte
                      l'y appelle, et le rappelle quand il s'arrête à plus de 300 m de lui. Avec --ping, --gigue,
                      --perte et --gel (0,3 s figé toutes les 4 s) au choix
  test_player --self-test                      vérifie les échanges avec un hôte simulé, sans le jeu

  --enregistre FICHIER  écrit dans ce nouveau fichier ce que l'hôte dit de lui et de sa rue, pour --rejoue : pas de nom, pas
                      de message, rien de l'invitation ni des autres joueurs ; une heure ou 400 Mo au plus. Le
                      mieux : --scenario passager, qui suit l'hôte à pied et en voiture
  --name NOM          nom affiché, 12 octets au plus (Testeur)
  --seconds N         durée avant de partir (60)
  --players N         nombre de faux joueurs en même temps, 1 à 7 (1)
  --ping N            mauvaise ligne, aussi avec --heberge : N ms aller et retour de plus,
  --gigue N           jusqu'à N ms de plus par paquet, qui peuvent se doubler,
  --perte N           et N paquets sur cent qui n'arrivent jamais
  --coupe N           ligne coupée dans les deux sens pendant N s (60 au plus), après 30 s entière, et ainsi de
                      suite ; dit quand. Avec --heberge et 15 : la rue de l'hôte doit rester là, arrêtée, sans
                      rien qui disparaisse, et repartir sans doublon. Avec 25 : l'hôte est cru parti après 20 s, et
                      les rues de l'invité reviennent aussitôt
  --objet 0xCLE       modèle de l'objet du scénario objets, par sa clé de 64 bits ; sans elle, celui
                      du premier objet que l'hôte partage
  --tenue NOM         hote : porte ce que porte l'hôte, et prend son personnage ; nue : ne porte rien.
                      Avec tous les scénarios ; sans elle, l'hôte lui donne la tenue du personnage
  --scenario NOM      marche     marche puis court en cercle à 4 m de l'hôte (par défaut)
                      visee      vise et tire en l'air
                      vehicule   monte en voiture, tourne à 12 m, redescend
                      epave      comme vehicule, et sa voiture explose au bout de 8 s, reste une épave 6 s,
                                 puis est réparée d'un coup et repart ; un tour de 24 s, recommencé. Elle doit
                                 redevenir neuve dans le jeu, sans rester brûlée
                      usure      comme vehicule, et le moteur s'use : de neuf à presque rien en 30 s, 10 s ainsi,
                                 puis réparé, et recommence ; chaque quart perdu est dit. La voiture doit fumer
                                 dans le jeu avant tout feu
                      glisse     3 s à pied, puis en voiture, à 12 m devant l'hôte et en travers de son regard : demi-tours au
                                 frein à main à 60 puis à 100 km/h, tête-à-queue d'un tour et demi à 80,
                                 freinage à 80 puis demi-tour sur place ; recommencé. Il faut du plat, sans
                                 rien : 90 m à droite de l'hôte, 60 m à gauche. Chaque manoeuvre est dite
                      s-eloigne  3 s à pied, puis en voiture, tout droit où l'hôte regardait, à travers tout : à 200 m
                                 (y reste 25 s), à 2 km (25 s), revient à 200 m (25 s) puis à 12 m (12 s) ; un tour
                                 de 4 min, recommencé. L'hôte ne bouge pas. Chaque départ et chaque arrêt est dit.
                                 Dans le journal de l'hôte : what the guests see of these streets
                      belier     3 s à pied, puis percute par l'arrière les voitures des rues de l'hôte, une toutes
                                 les 10 s : arrêtée puis en marche, à 30 puis 80 km/h, vers 20 m puis 150 m de
                                 l'hôte (80 s en tout, recommencé). Chaque choc est dit, avec sa distance. Pour la
                                 mesure du choc : LEONIDA_ONLINE_SHOCKS=1 chez l'hôte
                      frappe     va contre le passant le plus proche de l'hôte et le frappe toutes les 3 s, 15 de vie
                                 à chaque fois ; un coup sur trois le met au sol. Il refait le dernier coup de
                                 l'hôte : frappez une fois devant lui, ou --coup 0xCLE. Il dit aussi quels
                                 passants l'hôte annonce au sol, relevés ou morts
                      porte      va contre le passant le plus proche de l'hôte, le prend à 5 s, marche 15 m avec
                                 lui, le pose à 17 s ; un tour de 24 s, recommencé. Dit aussi qui l'hôte porte
                      helico     3 s à pied, décolle, tourne à 30 m et 40 m de haut, s'éloigne à
                                 260 m, revient et se pose (60 s au moins pour tout voir)
                      course     marche, puis fait la course que l'hôte lance (F1 > En ligne >
                                 Course) : en voiture, tout droit, et dit quand il arrive
                      hauteur    monte et descend une pente en courant, saute, conduit 3 s, monte de
                                 3 m d'un coup et redescend, puis saute et se tait 1 s en l'air ;
                                 un tour de 19 s, recommencé
                      chute      à 8 m droit devant l'hôte, tombe de 6 m à 3 s, de 15 m à 8 s et de
                                 40 m à 14 s, sans s'être tenu en l'air avant ; renversé à
                                 20 s, se relève à 23 s ; grimpe de 2,5 m à 25 s et redescend ; un
                                 tour de 29 s, recommencé
                      parachute  à 12 m de l'hôte, saute de 200 m à 3 s, ouvre à 6 s, se laisse porter,
                                 largue à 12 s, ouvre l'autre à 13,5 s et se pose vers 26 s ; marche ;
                                 un tour de 32 s, recommencé
                      objets     fait apparaître une voiture à 2 s et un objet à 4 s près de
                                 l'hôte, les redit chaque seconde, les enlève 4 s avant la fin
                      lance      à 4 m de l'hôte, lance un cocktail molotov 8 m devant lui (à 4 s, il éclate
                                 à 5 s : 12 feux, un seul après 1 s, éteint à 15 s), une grenade 12 m
                                 devant (à 22 s, éclate à 25 s), une bombe collante 10 m devant (à 30 s,
                                 éclate à 35 s) ; vise l'endroit 1,2 s avant et fait le geste ; un tour
                                 de 40 s, recommencé. Il a en main ce qu'il va lancer, bien avant le
                                 geste. Si l'hôte a lancé quelque chose, il prend et lance la même
                                 chose ; l'objet en vol n'a un modèle qu'à partir de là, ou avec
                                 --objet 0xCLE
                        --arme 0xCLE l'arme qu'il a en main pour les trois, par sa clé de 32 bits
                                     (cocktail 0x517AB3F0, grenade 0xC24E18BF, bombe 0x25EAE03C)
                      brule      marche puis court en cercle à 4 m de l'hôte, et brûle de 4 s à 12 s :
                                 son personnage doit être en flammes chez l'hôte, et continuer son
                                 chemin ; un tour de 20 s, recommencé
                      fumee      à 4 m de l'hôte, sa grenade fume 9 m devant lui, de 4 s à 20 s ; elle
                                 roule de 3 m pendant la première seconde et demie ; un tour de 30 s,
                                 recommencé
                      gaz        la même chose avec du gaz : qui se tient dedans doit suffoquer, si les
                                 joueurs peuvent se tirer dessus
                      cadeau     propose une arme à l'hôte jusqu'à sa réponse, puis de l'argent
                      loin       reste à 300 m de l'hôte ; quand il vient (F4 > Ensemble > Aller à),
                                 le touche 10 s plus tard et dit si sa vie a baissé (il faut que les
                                 joueurs puissent se tirer dessus)
                      emprunt    prend la voiture d'où l'hôte vient de descendre, la conduit 10 s et
                                 quitte la partie dedans ; les autres joueurs (--players 2) disent
                                 combien de voitures du menu F4 l'hôte a encore
                      passager   attend à 4 m, sans bouger ; quand l'hôte est au volant d'un véhicule
                                 arrêté depuis 1 s, monte par la portière, reste assis tant que
                                 l'hôte conduit et descend avec lui ; 5 s à pied, puis recommence.
                                 L'heure (UTC) de chaque touche, de chaque place prise et de chaque
                                 descente est dite. Le joueur 1 prend la place 1, le 2 la place 2...
                        --places N   places du véhicule, celle du conducteur comprise, 2 à 16 (4) :
                                     l'hôte ne les dit pas ; qui n'en a pas reste à pied
                        --trajet N   descend N secondes après s'être assis, dès que le véhicule est
                                     arrêté, même si l'hôte reste au volant
                      portes     roule coffre ouvert (12 s), puis à pied : 4 s après que l'hôte a
                                 ouvert ou fermé une porte du jeu, la referme ou la rouvre du même
                                 côté, et recommence. Sans manette, dans le jeu de
                                 l'hôte : online share:door pousse la porte libre la plus proche
                      hostile-partage  tout ce qu'un mauvais joueur peut envoyer au partage :
                                 trop, trop loin, trop souvent, faux modèles, paquets abîmés
                      chat       envoie un message
                      muet       rejoint l'hôte puis n'envoie plus rien
                      coupure    disparaît à la fin sans prévenir

Adresses acceptées : 127.0.0.1 et le réseau local (10.x, 172.16-31.x, 192.168.x).
Code de sortie : 0 si l'hôte a répondu et envoyé sa position à chaque joueur, 1 sinon,
2 si une option est fausse.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scenario {
    Walk,
    Aim,
    Drive,
    /// The same, and its engine wears out.
    Wear,
    /// The same, and it blows up, and is whole again.
    Wreck,
    Skid,
    /// Drives two kilometres away from the host, and comes back.
    FarOff,
    /// Runs into the cars of the host's streets.
    Ram,
    /// Hits the nearest of the host's passers-by.
    Brawl,
    /// Takes the nearest of them in their arms, and walks off.
    Carry,
    Fly,
    Race,
    Heights,
    Falls,
    Parachute,
    Things,
    Gift,
    Throw,
    Burn,
    /// Smoke or gas: the title's kind of it.
    Cloud(u8),
    Far,
    Borrow,
    Ride,
    Doors,
    HostileShare,
    Chat,
    Mute,
    Vanish,
}

/// What the player says it wears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outfit {
    /// Nothing is said of it.
    Own,
    /// What the host does.
    Host,
    /// Nothing.
    Bare,
}

impl Scenario {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "marche" => Self::Walk,
            "visee" => Self::Aim,
            "vehicule" => Self::Drive,
            "usure" => Self::Wear,
            "epave" => Self::Wreck,
            "glisse" => Self::Skid,
            "s-eloigne" => Self::FarOff,
            "belier" => Self::Ram,
            "frappe" => Self::Brawl,
            "porte" => Self::Carry,
            "helico" => Self::Fly,
            "course" => Self::Race,
            "hauteur" => Self::Heights,
            "chute" => Self::Falls,
            "parachute" => Self::Parachute,
            "objets" => Self::Things,
            "cadeau" => Self::Gift,
            "lance" => Self::Throw,
            "brule" => Self::Burn,
            "fumee" => Self::Cloud(13),
            "gaz" => Self::Cloud(14),
            "loin" => Self::Far,
            "emprunt" => Self::Borrow,
            "passager" => Self::Ride,
            "portes" => Self::Doors,
            "hostile-partage" => Self::HostileShare,
            "chat" => Self::Chat,
            "muet" => Self::Mute,
            "coupure" => Self::Vanish,
            _ => return None,
        })
    }

    /// Whether the player tells the host it leaves.
    fn says_goodbye(self) -> bool {
        !matches!(self, Self::Mute | Self::Vanish)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub to: SocketAddr,
    /// What the host's invitation has behind its address.
    pub secret: Option<Secret>,
    pub name: String,
    pub seconds: u64,
    pub players: usize,
    pub scenario: Scenario,
    /// The model of the object of [`Scenario::Things`].
    pub object: Option<u64>,
    /// The move of [`Scenario::Brawl`], by the title's key; without one, the last the host made.
    pub blow: Option<u32>,
    /// What is in the hand of [`Scenario::Throw`], by the title's key; without it, what the host threw last or its own.
    pub weapon: Option<u32>,
    pub outfit: Outfit,
    /// Those of the host's vehicle, for [`Scenario::Ride`], and how long a ride is.
    pub places: u8,
    pub ride: Option<Duration>,
    pub line: Quality,
    /// Where what the host tells of its street is written (`tape.rs`).
    pub record: Option<PathBuf>,
}

#[derive(Debug, PartialEq)]
enum Command {
    Join(Config),
    Host(Hosting),
    SelfTest,
    Help,
}

/// The host's address, if it is this PC or a private IPv4 one. No host names: looking one up
/// would send a packet to a name server.
fn local_target(text: &str) -> Result<SocketAddr, String> {
    let addr = text
        .parse::<SocketAddrV4>()
        .or_else(|_| {
            text.parse::<Ipv4Addr>()
                .map(|ip| SocketAddrV4::new(ip, DEFAULT_COOP_PORT))
        })
        .map_err(|_| format!("adresse illisible : {text} (attendu : 127.0.0.1:7788)"))?;
    if addr.port() == 0 {
        return Err("le port 0 n'existe pas".to_owned());
    }
    if *addr.ip() != Ipv4Addr::LOCALHOST && !addr.ip().is_private() {
        return Err(format!(
            "{} refusée : seulement 127.0.0.1 et le réseau local",
            addr.ip()
        ));
    }
    Ok(SocketAddr::V4(addr))
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Command, String> {
    let mut args = args;
    let mut to = None;
    let mut secret = None;
    let mut name = "Testeur".to_owned();
    let mut seconds = 60;
    let mut players = 1;
    let mut scenario = Scenario::Walk;
    let mut object = None;
    let (mut blow, mut weapon, mut brawls, mut carries) = (None, None, false, false);
    let mut outfit = Outfit::Own;
    let mut places = PLACES;
    let mut ride = None;
    let mut line = Quality::default();
    let (mut hosts, mut port, mut frames, mut people, mut burns) = (None, HOSTING_PORT, None, None, false);
    let (mut aircraft, mut parked) = (player::HELICOPTER, None);
    let (mut full, mut models, mut cars, mut walkers, mut turnover, mut freezes) = (false, None, 120, 100, 5, false);
    let mut leaves = None;
    let (mut jumps, mut jumps_to, mut apart, mut together) = (None, None, 20, 25);
    let (mut record, mut tape) = (None, None);
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("il manque la valeur de {arg}"))
        };
        match arg.as_str() {
            "--help" | "-h" => return Ok(Command::Help),
            "--self-test" => return Ok(Command::SelfTest),
            "--to" => to = Some(local_target(&value()?)?),
            "--invite" => {
                let v = value()?;
                let place;
                (place, secret) = invited(&v)?;
                to = place.or(to);
            }
            "--heberge" => {
                let v = value()?;
                let new = v.eq_ignore_ascii_case("neuf");
                let secret = if new { Secret::random() } else { Secret::parse(&v) };
                hosts = Some(secret.ok_or("--heberge : huit lettres comme 4HTQ-XB7P, ou neuf")?);
            }
            "--port" => port = number(&arg, &value()?, 1, 65_535)? as u16,
            "--images" => frames = Some(number(&arg, &value()?, 5, 120)?),
            "--modeles" => {
                let v = value()?;
                let text = std::fs::read_to_string(&v).map_err(|e| format!("--modeles : {v} : {e}"))?;
                models = Some(crowd::Models::read(&text).map_err(|e| format!("--modeles : {v} : {e}"))?);
            }
            "--voitures" => cars = number(&arg, &value()?, 0, 400)?,
            "--va-et-vient" => turnover = number(&arg, &value()?, 0, 50)?,
            "--gel" => freezes = true,
            "--s-eloigne" => leaves = Some(number(&arg, &value()?, 10, 250)?),
            "--enregistre" => record = Some(PathBuf::from(value()?)),
            "--rejoue" => tape = Some(PathBuf::from(value()?)),
            "--ping" => line.ping_ms = number(&arg, &value()?, 0, 2_000)?,
            "--gigue" => line.jitter_ms = number(&arg, &value()?, 0, 1_000)?,
            "--perte" => line.loss_pct = number(&arg, &value()?, 0, 90)?,
            "--coupe" => line.cut_s = number(&arg, &value()?, 1, 60)?,
            "--name" => {
                name = value()?.trim().to_owned();
                if name.is_empty() {
                    return Err("le nom est vide".to_owned());
                }
            }
            "--seconds" => {
                seconds = value()?
                    .parse()
                    .ok()
                    .filter(|n| (1..=86_400).contains(n))
                    .ok_or("--seconds : un nombre de 1 à 86400")?;
            }
            "--players" => {
                players = value()?
                    .parse()
                    .ok()
                    .filter(|n| (1..=MAX_PLAYERS).contains(n))
                    .ok_or("--players : un nombre de 1 à 7")?;
            }
            "--objet" => object = Some(model(&arg, &value()?)?),
            "--coup" => {
                let key = model(&arg, &value()?)?;
                blow = Some(u32::try_from(key).map_err(|_| "--coup : une clé de 32 bits".to_owned())?);
            }
            "--arme" => {
                let key = model(&arg, &value()?)?;
                weapon = Some(u32::try_from(key).map_err(|_| "--arme : une clé de 32 bits".to_owned())?);
            }
            "--bagarre" => brawls = true,
            "--porte" => carries = true,
            // (A model's key, or how many there are of a full street.)
            "--passants" => match value()? {
                v if v.starts_with("0x") => people = Some(model(&arg, &v)?),
                v => walkers = number(&arg, &v, 0, 400)?,
            },
            "--avion" => aircraft = model(&arg, &value()?)?,
            "--garees" => parked = Some(number(&arg, &value()?, 0, 300)?),
            "--feu" => burns = true,
            "--sauts" => jumps = Some(number(&arg, &value()?, 1, 500)?),
            "--vers" => jumps_to = Some(place(&arg, &value()?)?),
            "--separes" => apart = number(&arg, &value()?, 1, 3_600)?,
            "--ensemble" => together = number(&arg, &value()?, 1, 3_600)?,
            "--tenue" => {
                outfit = match value()?.as_str() {
                    "hote" | "hôte" => Outfit::Host,
                    "nue" => Outfit::Bare,
                    v => return Err(format!("--tenue : hote ou nue, pas {v}")),
                };
            }
            "--places" => {
                places = value()?
                    .parse()
                    .ok()
                    .filter(|n| (2..=MAX_PLACES).contains(n))
                    .ok_or("--places : un nombre de 2 à 16")?;
            }
            "--trajet" => {
                let seconds = value()?.parse().ok().filter(|n| (1..=86_400).contains(n));
                ride = Some(Duration::from_secs(seconds.ok_or("--trajet : un nombre de 1 à 86400")?));
            }
            "--scenario" => {
                let v = value()?;
                if v == "rue" {
                    full = true;
                    continue;
                }
                scenario = Scenario::parse(&v).ok_or_else(|| format!("scénario inconnu : {v}"))?;
            }
            _ => return Err(format!("option inconnue : {arg}")),
        }
    }
    if leaves.is_some() && !full {
        return Err("--s-eloigne : seulement avec --heberge et --scenario rue".to_owned());
    }
    if tape.is_some() && (hosts.is_none() || full || jumps.is_some()) {
        return Err("--rejoue : avec --heberge, sans --scenario rue ni --sauts".to_owned());
    }
    if record.is_some() && (hosts.is_some() || players != 1) {
        return Err("--enregistre : chez un vrai hôte, avec un seul faux joueur".to_owned());
    }
    if full && hosts.is_none() {
        return Err("--scenario rue : seulement avec --heberge".to_owned());
    }
    if let Some(secret) = hosts {
        if full && jumps.is_some() {
            return Err("--sauts a sa propre rue : sans --scenario rue".to_owned());
        }
        let frames = frames.unwrap_or(if full { 30 } else { 28 });
        let street = if full {
            let counts = crowd::Counts { cars, people: walkers, parked: parked.unwrap_or(120), turnover: turnover as f32 };
            Some((counts, models.ok_or("--scenario rue : il manque --modeles FICHIER")?))
        } else {
            None
        };
        let parked = parked.unwrap_or(0).min(150);
        let jumps = jumps.map(|many| jumps::Wanted { many, to: jumps_to, apart_s: apart as f32, together_s: together as f32 });
        return Ok(Command::Host(Hosting { port, secret, seconds, frames, line, people, aircraft, parked, burns, brawls, carries, street, leaves, freezes, jumps, tape }));
    }
    if jumps.is_some() {
        return Err("--sauts : seulement avec --heberge".to_owned());
    }
    let to = to.ok_or("il manque --invite INVITATION, ou --to ADRESSE[:PORT]")?;
    Ok(Command::Join(Config {
        to,
        secret,
        name,
        seconds,
        players,
        scenario,
        object,
        blow,
        weapon,
        outfit,
        places,
        ride,
        line,
        record,
    }))
}

fn number(of: &str, v: &str, least: u32, most: u32) -> Result<u32, String> {
    v.parse().ok().filter(|n| (least..=most).contains(n)).ok_or_else(|| format!("{of} : un nombre de {least} à {most}"))
}

/// Three numbers, as the menu says a place.
fn place(of: &str, v: &str) -> Result<[f32; 3], String> {
    let all: Vec<f32> = v.split(',').filter_map(|n| n.trim().parse().ok()).filter(|n: &f32| n.is_finite()).collect();
    <[f32; 3]>::try_from(all).map_err(|_| format!("{of} : X,Y,Z comme -1334.2,819.0,4.2"))
}

/// A model's 64-bit key.
fn model(of: &str, v: &str) -> Result<u64, String> {
    let key = v.strip_prefix("0x").and_then(|hex| u64::from_str_radix(hex, 16).ok());
    key.ok_or_else(|| format!("{of} : {v} n'est pas une clé 0x..."))
}

/// Where an invitation leads, and its secret; or a secret alone, for `--to`. What is wrong with it
/// is said without it.
fn invited(text: &str) -> Result<(Option<SocketAddr>, Option<Secret>), String> {
    if let Some(secret) = Secret::parse(text) {
        return Ok((None, Some(secret)));
    }
    match leonida_invite::split(text) {
        (to, Found::Whole(secret)) if to.contains('.') && !to.contains(' ') => {
            Ok((Some(local_target(&to)?), Some(secret)))
        }
        (_, Found::Whole(_)) => {
            Err("--invite : le faux joueur rejoint par une adresse, pas par un code de salon".into())
        }
        _ => Err("--invite : l'invitation n'est pas entière (127.0.0.1:7788#4HTQ-XB7P)".into()),
    }
}

/// The name of player `index` of `count`: numbered when there are several, the number kept within
/// what the packet holds.
fn player_name(base: &str, index: usize, count: usize) -> String {
    let room = if count > 1 {
        MAX_NAME_BYTES - 1
    } else {
        MAX_NAME_BYTES
    };
    let mut name = String::from_utf8_lossy(truncate_utf8_bytes(base, room)).into_owned();
    if count > 1 {
        name.push_str(&(index + 1).to_string());
    }
    name
}

/// As in the log of the game: 00:05:16.1.
fn time_of_day(now: SystemTime) -> String {
    let ms = now.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let s = ms / 1000 % 86_400;
    format!("{:02}:{:02}:{:02}.{}", s / 3600, s / 60 % 60, s % 60, ms % 1000 / 100)
}

/// Plays the scenario with every player from this one thread, then leaves. `print` shows a line a
/// second for each player.
pub fn run(config: &Config, print: bool) -> std::io::Result<Vec<Player>> {
    let mut players = (0..config.players)
        .map(|i| Player::new(config, i, player_name(&config.name, i, config.players)))
        .collect::<std::io::Result<Vec<_>>>()?;
    let start = Instant::now();
    let length = Duration::from_secs(config.seconds);
    // (What they do goes by the time since they met the host: where that took long, its end was cut off - the last word of a
    // scenario, that it gets out, that it takes back what it gave.)
    let ends = |players: &[Player]| {
        let met = players.iter().filter_map(Player::met_at).max();
        met.map_or(start + length, |met| (start + length).max(met + length - MEETS_WITHIN))
    };
    let mut next_state = start;
    let mut next_line = start + Duration::from_secs(1);
    loop {
        let now = Instant::now();
        for p in &mut players {
            p.receive(now);
        }
        if now >= next_state {
            for p in &mut players {
                p.tick(now);
            }
            for p in &mut players {
                for said in p.take_news() {
                    if print {
                        println!("[{} UTC] {} : {said}", time_of_day(SystemTime::now()), p.name);
                    }
                }
            }
            next_state += STATE_INTERVAL;
            if next_state < now {
                // The PC was busy: go on from here instead of catching up in a burst.
                next_state = now + STATE_INTERVAL;
            }
        }
        if now >= next_line {
            next_line += Duration::from_secs(1);
            if print {
                for p in &mut players {
                    println!("[{:3} s] {}", start.elapsed().as_secs(), p.status(now));
                    if let Some(said) = p.tape().filter(|_| start.elapsed().as_secs().is_multiple_of(5)) {
                        println!("        {said}");
                    }
                }
            }
        }
        if now >= ends(&players) || players.iter().all(Player::is_out) {
            break;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    if config.scenario.says_goodbye() {
        for p in &mut players {
            p.say_goodbye();
        }
    }
    Ok(players)
}

fn join(config: &Config) -> ExitCode {
    println!(
        "{} faux joueur(s) vers {}, scénario {:?}, {} s",
        config.players, config.to, config.scenario, config.seconds
    );
    let mut players = match run(config, true) {
        Ok(players) => players,
        Err(e) => {
            eprintln!("impossible d'ouvrir le port du joueur, ou le fichier de --enregistre (il doit être nouveau) : {e}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "Fin{}.",
        if config.scenario.says_goodbye() {
            ""
        } else {
            " sans prévenir l'hôte"
        }
    );
    for p in &mut players {
        println!("  {}", p.verdict());
        if let Some(said) = p.tape() {
            println!("  {said}");
        }
    }
    if players.iter().all(Player::met_host) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn main() -> ExitCode {
    match parse_args(std::env::args().skip(1)) {
        Ok(Command::Help) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ok(Command::SelfTest) => {
            if self_test::run_all() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Ok(Command::Join(config)) => join(&config),
        Ok(Command::Host(with)) => match hosts::run(&with) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => {
                if with.jumps.is_none() {
                    println!("Personne n'est venu dire où il est.");
                }
                ExitCode::FAILURE
            }
            Err(e) => {
                eprintln!("impossible d'ouvrir la partie (port {}) : {e}", with.port);
                ExitCode::FAILURE
            }
        },
        Err(why) => {
            eprintln!("{why}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Command, String> {
        parse_args(line.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn only_this_pc_and_the_local_network_are_accepted() {
        for ok in [
            "127.0.0.1:7788",
            "192.168.1.20:7788",
            "10.0.0.4:1",
            "172.16.0.9",
            "127.0.0.1",
        ] {
            assert!(local_target(ok).is_ok(), "{ok}");
        }
        assert_eq!(
            local_target("192.168.1.20").unwrap().port(),
            DEFAULT_COOP_PORT
        );
        for no in [
            "8.8.8.8:7788",
            "172.32.0.1:7788",
            "100.64.0.1:7788",
            "0.0.0.0:7788",
            "255.255.255.255:7788",
            "224.0.0.1:7788",
            "[::1]:7788",
            "localhost:7788",
            "example.com:7788",
            "127.0.0.1:0",
            "",
        ] {
            assert!(local_target(no).is_err(), "{no}");
        }
    }

    #[test]
    fn options_are_read_and_wrong_ones_refused() {
        let Ok(Command::Join(c)) =
            parse("--to 127.0.0.1:7788 --name Bob --seconds 5 --players 3 --scenario vehicule")
        else {
            panic!("a full command line must be read");
        };
        assert_eq!((c.name.as_str(), c.seconds, c.players), ("Bob", 5, 3));
        assert_eq!(c.scenario, Scenario::Drive);
        assert_eq!(Scenario::parse("helico"), Some(Scenario::Fly));
        assert_eq!(Scenario::parse("course"), Some(Scenario::Race));
        assert_eq!(Scenario::parse("hauteur"), Some(Scenario::Heights));
        assert_eq!(Scenario::parse("hostile-partage"), Some(Scenario::HostileShare));
        assert_eq!(Scenario::parse("loin"), Some(Scenario::Far));
        assert_eq!(Scenario::parse("lance"), Some(Scenario::Throw));
        assert_eq!(Scenario::parse("brule"), Some(Scenario::Burn));
        assert_eq!(["fumee", "gaz"].map(Scenario::parse), [Some(Scenario::Cloud(13)), Some(Scenario::Cloud(14))]);
        assert_eq!(Scenario::parse("emprunt"), Some(Scenario::Borrow));
        assert_eq!((c.outfit, c.places, c.ride), (Outfit::Own, PLACES, None));
        let Ok(Command::Join(c)) =
            parse("--to 127.0.0.1 --scenario passager --places 2 --trajet 20 --tenue hote")
        else {
            panic!("a ride in the host's clothes must be read");
        };
        assert_eq!((c.scenario, c.outfit, c.places), (Scenario::Ride, Outfit::Host, 2));
        assert_eq!(c.ride, Some(Duration::from_secs(20)));
        let Ok(Command::Join(c)) = parse("--to 127.0.0.1 --scenario objets --objet 0xAB") else {
            panic!("an object by its key must be read");
        };
        assert_eq!((c.scenario, c.object), (Scenario::Things, Some(0xAB)));
        // The invitation, whole or in two parts; never in what is printed of it.
        let secret = Secret::parse("4HTQ-XB7P");
        for line in [
            "--invite 127.0.0.1:7788#4HTQ-XB7P",
            "--invite 127.0.0.1#4htqxb7p",
            "--to 127.0.0.1:7788 --invite 4HTQ-XB7P",
        ] {
            let Ok(Command::Join(c)) = parse(line) else { panic!("{line}") };
            assert_eq!((c.to.port(), &c.secret), (7788, &secret), "{line}");
            assert!(!format!("{c:?}").contains("4HTQ"));
        }
        for no in ["8.8.8.8:7788#ZZ99-ZZ99", "K7M-9P2-ZZ99-ZZ99", "127.0.0.1:7788#ZZ99", "ZZ99"] {
            let why = parse(&format!("--invite {no}")).expect_err(no);
            assert!(!why.contains("ZZ99"), "{why}");
        }
        for no in [
            "",
            "--name Bob",
            "--invite 4HTQ-XB7P",
            "--to 8.8.8.8",
            "--to 127.0.0.1 --players 8",
            "--to 127.0.0.1 --players 0",
            "--to 127.0.0.1 --seconds 0",
            "--to 127.0.0.1 --scenario vole",
            "--to 127.0.0.1 --objet borne",
            "--to 127.0.0.1 --tenue rouge",
            "--to 127.0.0.1 --places 1",
            "--to 127.0.0.1 --trajet 0",
            "--to 127.0.0.1 --what",
            "--to 127.0.0.1 --perte 95",
            "--heberge ZZ99",
            "--heberge 4HTQ-XB7P --port 0",
            "--heberge 4HTQ-XB7P --sauts 0",
            "--heberge 4HTQ-XB7P --sauts 3 --vers 1,2",
            "--heberge 4HTQ-XB7P --sauts 3 --vers 1,2,NaN",
            "--to 127.0.0.1 --sauts 3",
            "--to",
        ] {
            assert!(parse(no).is_err(), "{no}");
        }
    }

    #[test]
    fn a_game_can_be_hosted_and_the_line_be_bad() {
        let Ok(Command::Host(h)) = parse("--heberge 4htqxb7p --seconds 300 --ping 80 --gigue 20 --perte 2") else {
            panic!("a host must be read");
        };
        assert_eq!((h.port, h.seconds, h.frames), (HOSTING_PORT, 300, 28));
        assert_eq!(h.line, Quality { ping_ms: 80, jitter_ms: 20, loss_pct: 2, cut_s: 0 });
        let Ok(Command::Host(cut)) = parse("--heberge 4htqxb7p --coupe 15") else { panic!("a cut must be read") };
        assert_eq!(cut.line.cut_s, 15);
        assert_eq!(hosts::invitation(h.port, &h.secret), "127.0.0.1:7790#4HTQ-XB7P");
        assert_eq!(h.jumps, None);
        let Ok(Command::Host(j)) = parse("--heberge 4htqxb7p --sauts 30 --vers -1334.2,819.0,4.2 --separes 12") else {
            panic!("jumps must be read");
        };
        let to = Some([-1334.2, 819.0, 4.2]);
        assert_eq!(j.jumps, Some(jumps::Wanted { many: 30, to, apart_s: 12.0, together_s: 25.0 }));
        assert!(!format!("{h:?}").contains("4HTQ"));
        let Ok(Command::Join(c)) = parse("--to 127.0.0.1 --perte 5") else { panic!("a bad line must be read") };
        assert_eq!(c.line, Quality { loss_pct: 5, ..Quality::default() });
    }

    #[test]
    fn the_time_is_that_of_the_games_log() {
        let at = SystemTime::UNIX_EPOCH + Duration::from_millis(86_400_000 * 20_000 + 316_190);
        assert_eq!(time_of_day(at), "00:05:16.1");
    }

    #[test]
    fn numbered_names_still_differ_once_cut_to_the_packet() {
        assert_eq!(player_name("Testeur", 0, 1), "Testeur");
        assert_eq!(
            player_name("Un nom bien trop long", 0, 1).len(),
            MAX_NAME_BYTES
        );
        assert_eq!(player_name("Un nom bien trop long", 6, 7), "Un nom bien7");
        assert!(player_name("ééééééééé", 1, 2).len() <= MAX_NAME_BYTES);
    }

    #[test]
    fn every_scenario_works_against_the_simulated_host() {
        assert!(self_test::run_all());
    }
}
