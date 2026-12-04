"""Lance un essai de RUSTFORGE-X dans une instance CurseForge, sans intervention.

Usage :
    python lancer_essai.py essai    [--froid] [--chauffe 300] [--max-min 45]
    python lancer_essai.py reprise  [--chauffe 60]
    python lancer_essai.py demarrage --chauffe 30
    python lancer_essai.py film                     (filme le chantier, encode un MP4)
    python lancer_essai.py --dry-run essai          (affiche la commande, ne lance rien)
    python lancer_essai.py --restaurer              (annule les changements d'un essai interrompu)

Ce que fait un essai, dans l'ordre :
  1. prend le verrou de lancement Minecraft (CLAUDE.md global, section 11) ;
  2. sauvegarde ce qu'il va toucher et le consigne dans `rfx-essai/sauvegarde/<horodatage>/` ;
  3. copie le monde `Test` en `rfx-essai` (l'original n'est jamais ouvert) ;
  4. met de cote Crash Assistant (RUSTFORGE-X refuse d'analyser avec lui) et pose le pilote ;
  5. lance le client avec la commande reconstruite depuis les JSON de version de CurseForge,
     directement dans le monde (`--quickPlaySingleplayer`) ;
  6. surveille le processus, avec une limite de temps ; ne tue que le processus qu'il a lance ;
  7. restaure l'etat d'avant (options.txt, mods deplaces, pilote retire), collecte les
     resultats dans `rfx-essai/resultats/<horodatage>/`, libere le verrou.

La restauration et la liberation du verrou se font meme en cas d'erreur.
"""
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
from datetime import datetime
from pathlib import Path

# Rien de personnel dans le code : tout part du dossier de l'utilisateur de la session, et
# l'instance se change par la variable d'environnement RFX_INSTANCE.
MAISON = Path.home()
INSTALL = MAISON / 'curseforge' / 'minecraft' / 'Install'
INSTANCE = Path(os.environ.get('RFX_INSTANCE')
                or MAISON / 'curseforge' / 'minecraft' / 'Instances' / 'Skyzer Adventure V2')
VERSION = 'forge-47.4.20'
JAVA = INSTALL / 'java' / 'java-runtime-gamma' / 'bin' / 'java.exe'
VERROU = MAISON / '.claude' / 'lancement-minecraft.txt'
FILE = MAISON / '.claude' / 'lancement-minecraft-attente.txt'
PILOTE = Path(__file__).parent / 'pilote' / 'build' / 'libs' / 'rfxessai-1.0.jar'
CHANTIER = Path(__file__).parent / 'chantier.txt'
ENCODEUR = Path(__file__).parent / 'build' / 'MfEncoder.exe'
DEPOT = Path(__file__).resolve().parents[2]
JARS_RFX = ('rustforgex-1.0-SNAPSHOT.jar', 'rustforgex-launch-1.0-SNAPSHOT.jar')
MONDE_SOURCE = 'Test'
MONDE_ESSAI = 'rfx-essai'
PROJET = 'RUSTFORGE-X'

JVM = ['-Xms2G', '-Xmx8G', '-Xss1M', '-XX:+UseG1GC', '-XX:+ParallelRefProcEnabled',
       '-XX:MaxGCPauseMillis=200', '-XX:+UnlockExperimentalVMOptions',
       '-XX:+DisableExplicitGC', '-XX:G1NewSizePercent=40', '-XX:G1MaxNewSizePercent=50',
       '-XX:G1HeapRegionSize=16M', '-XX:G1ReservePercent=15', '-XX:G1HeapWastePercent=5',
       '-XX:G1MixedGCCountTarget=4', '-XX:InitiatingHeapOccupancyPercent=20',
       '-XX:G1MixedGCLiveThresholdPercent=90', '-XX:G1RSetUpdatingPauseTimePercent=5',
       '-XX:SurvivorRatio=32', '-XX:+PerfDisableSharedMem', '-XX:MaxTenuringThreshold=1']


def joueur() -> tuple:
    """Nom et UUID du joueur de l'instance : l'entree la plus recente de `usercache.json`."""
    cache = json.loads((INSTANCE / 'usercache.json').read_text(encoding='utf-8'))
    recent = max(cache, key=lambda e: e['expiresOn'])
    return recent['name'], recent['uuid']


def maintenant() -> str:
    return datetime.now().strftime('%Y-%m-%d_%H-%M-%S')


def log(message: str) -> None:
    print(f"[{datetime.now():%H:%M:%S}] {message}", flush=True)


# ---------------------------------------------------------------- verrou

def lire(chemin: Path) -> str:
    try:
        return chemin.read_text(encoding='utf-8').strip()
    except FileNotFoundError:
        return ''


def prendre_verrou(libelle: str, attente_max_s: int) -> None:
    """Prend le verrou quand il est vide et que l'on est en tete de la file."""
    debut = time.time()
    inscrit = False
    while True:
        plein = lire(VERROU)
        file = [ligne for ligne in lire(FILE).splitlines() if ligne.strip()]
        en_tete = not file or file[0].startswith(PROJET)
        if not plein and en_tete:
            # L'heure est celle de la PRISE, pas de l'inscription : les autres sessions s'en
            # servent pour estimer ma fin. Re-test « fichier vide » juste avant d'ecrire.
            ma_ligne = f"{PROJET} — {libelle} — {datetime.now():%H:%M}"
            if lire(VERROU):
                continue
            VERROU.write_text(ma_ligne + '\n', encoding='utf-8')
            retirer_de_la_file()
            log(f"verrou pris : {ma_ligne}")
            return
        if not inscrit and not any(ligne.startswith(PROJET) for ligne in file):
            with FILE.open('a', encoding='utf-8') as f:
                f.write(f"{PROJET} — {libelle} — {datetime.now():%H:%M}" + '\n')
            inscrit = True
            log(f"verrou pris par « {plein[:90]} » : inscrit dans la file")
        if time.time() - debut > attente_max_s:
            retirer_de_la_file()
            raise SystemExit(f"verrou toujours pris apres {attente_max_s} s : {plein}")
        time.sleep(30)


def retirer_de_la_file() -> None:
    restantes = [ligne for ligne in lire(FILE).splitlines()
                 if ligne.strip() and not ligne.startswith(PROJET)]
    FILE.write_text(''.join(ligne + '\n' for ligne in restantes), encoding='utf-8')


def noter_pid(pid: int) -> None:
    ligne = lire(VERROU)
    if ligne.startswith(PROJET):
        VERROU.write_text(f"{ligne} — pid {pid}\n", encoding='utf-8')


def liberer_verrou() -> None:
    """Vide le verrou, seulement s'il est a nous."""
    if lire(VERROU).startswith(PROJET):
        VERROU.write_text('', encoding='utf-8')
        log('verrou libere')


# ---------------------------------------------------------------- sauvegarde

class Sauvegarde:
    """Chaque changement fait a l'instance est enregistre ici, et defait par `restaurer`."""

    def __init__(self, dossier: Path):
        self.dossier = dossier
        self.dossier.mkdir(parents=True, exist_ok=True)
        self.actions = []
        self.fichier = dossier / 'actions.json'
        if self.fichier.exists():
            self.actions = json.loads(self.fichier.read_text(encoding='utf-8'))

    def _ecrire(self) -> None:
        self.fichier.write_text(json.dumps(self.actions, indent=2, ensure_ascii=False),
                                encoding='utf-8')

    def copier_original(self, source: Path) -> None:
        cible = self.dossier / source.name
        if not cible.exists():
            shutil.copy2(source, cible)
        self.actions.append({'type': 'copie', 'source': str(source), 'sauvegarde': str(cible)})
        self._ecrire()

    def deplacer(self, source: Path, cible: Path) -> None:
        cible.parent.mkdir(parents=True, exist_ok=True)
        shutil.move(str(source), str(cible))
        self.actions.append({'type': 'deplace', 'origine': str(source), 'actuel': str(cible)})
        self._ecrire()

    def ajouter(self, chemin: Path) -> None:
        self.actions.append({'type': 'ajoute', 'chemin': str(chemin)})
        self._ecrire()

    def restaurer(self) -> None:
        for action in reversed(self.actions):
            try:
                if action['type'] == 'copie':
                    shutil.copy2(action['sauvegarde'], action['source'])
                elif action['type'] == 'deplace':
                    if Path(action['actuel']).exists():
                        shutil.move(action['actuel'], action['origine'])
                elif action['type'] == 'ajoute':
                    Path(action['chemin']).unlink(missing_ok=True)
            except OSError as e:
                log(f"restauration impossible pour {action} : {e}")
        self.actions = []
        self._ecrire()
        log('instance restauree')


# ---------------------------------------------------------------- commande

def regles_ok(regles, fonctions) -> bool:
    if not regles:
        return True
    autorise = False
    for regle in regles:
        correspond = True
        if 'os' in regle:
            systeme = regle['os']
            if systeme.get('name', 'windows') != 'windows':
                correspond = False
            # Mojang note `x86` (32 bits) et `arm64` ; l'absence de `arch` vaut 64 bits.
            if systeme.get('arch') in ('x86', 'arm64'):
                correspond = False
        for cle, valeur in regle.get('features', {}).items():
            if fonctions.get(cle, False) != valeur:
                correspond = False
        if correspond:
            autorise = regle['action'] == 'allow'
    return autorise


def charger_profil(identifiant: str) -> dict:
    chemin = INSTALL / 'versions' / identifiant / f'{identifiant}.json'
    profil = json.loads(chemin.read_text(encoding='utf-8'))
    parent = profil.get('inheritsFrom')
    if not parent:
        return profil
    base = charger_profil(parent)
    fusion = dict(base)
    fusion.update({k: v for k, v in profil.items() if v is not None and k not in
                   ('libraries', 'arguments')})
    cle = lambda lib: ':'.join(lib['name'].split(':')[:2] + lib['name'].split(':')[3:4])
    libs = {cle(l): l for l in base['libraries']}
    libs.update({cle(l): l for l in profil['libraries']})
    fusion['libraries'] = list(libs.values())
    fusion['arguments'] = {
        'game': base['arguments']['game'] + profil.get('arguments', {}).get('game', []),
        'jvm': base['arguments']['jvm'] + profil.get('arguments', {}).get('jvm', []),
    }
    return fusion


def chemin_bibliotheque(lib: dict) -> Path | None:
    artefact = lib.get('downloads', {}).get('artifact')
    if artefact and artefact.get('path'):
        return INSTALL / 'libraries' / artefact['path']
    groupe, nom, version, *reste = lib['name'].split(':')
    classifieur = f'-{reste[0]}' if reste else ''
    return (INSTALL / 'libraries' / groupe.replace('.', '/') / nom / version
            / f'{nom}-{version}{classifieur}.jar')


def arguments(liste, variables, fonctions) -> list:
    sortie = []
    for argument in liste:
        if isinstance(argument, dict):
            if not regles_ok(argument.get('rules'), fonctions):
                continue
            argument = argument['value']
        for valeur in (argument if isinstance(argument, list) else [argument]):
            sortie.append(re.sub(r'\$\{(\w+)\}', lambda m: variables.get(m.group(1), m.group(0)),
                                 valeur))
    return sortie


def construire_commande(scenario: str, proprietes: dict) -> list:
    profil = charger_profil(VERSION)
    nom_joueur, uuid_joueur = joueur()
    fonctions = {'has_custom_resolution': True, 'is_quick_play_singleplayer': True}
    classpath = []
    manquantes = []
    for lib in profil['libraries']:
        if not regles_ok(lib.get('rules'), fonctions):
            continue
        chemin = chemin_bibliotheque(lib)
        if chemin and chemin.exists():
            classpath.append(str(chemin))
        else:
            manquantes.append(lib['name'])
    if manquantes:
        raise SystemExit(f"bibliotheques absentes : {manquantes[:5]} ...")
    classpath.append(str(INSTALL / 'versions' / VERSION / f'{VERSION}.jar'))
    variables = {
        'natives_directory': str(INSTALL / 'natives' / VERSION),
        'launcher_name': 'rfx-essai', 'launcher_version': '1',
        'classpath': ';'.join(classpath), 'classpath_separator': ';',
        'library_directory': str(INSTALL / 'libraries'),
        'version_name': VERSION, 'version_type': 'release',
        'auth_player_name': nom_joueur, 'auth_uuid': uuid_joueur, 'auth_access_token': '0',
        'auth_xuid': '0', 'clientid': '0', 'user_type': 'msa',
        'game_directory': str(INSTANCE), 'assets_root': str(INSTALL / 'assets'),
        'assets_index_name': profil['assets'],
        'resolution_width': '1280', 'resolution_height': '720',
        'quickPlaySingleplayer': MONDE_ESSAI,
    }
    jvm = arguments(profil['arguments']['jvm'], variables, fonctions)
    jeu = arguments(profil['arguments']['game'], variables, fonctions)
    systeme = [f'-D{cle}={valeur}' for cle, valeur in proprietes.items()]
    return [str(JAVA)] + JVM + systeme + jvm + [profil['mainClass']] + jeu


# ---------------------------------------------------------------- essai

def crashs(instance: Path) -> set:
    dossier = instance / 'crash-reports'
    return {p.name for p in dossier.glob('*.txt')} if dossier.exists() else set()


def preparer(sauvegarde: Sauvegarde, args) -> None:
    # options.txt : le jeu le reecrit a la fermeture ; on remet l'original ensuite.
    sauvegarde.copier_original(INSTANCE / 'options.txt')

    # La base d'unites de l'utilisateur : toujours remise telle qu'avant, quel que soit l'essai.
    # Seul `--froid` la sauvegardait, et un film ou une reprise l'ecrasait (constate le
    # 2026-12-02). Absente au depart, elle est supprimee a la fin.
    base_utilisateur = INSTANCE / 'rustforgex' / 'cache' / 'workload.db'
    if base_utilisateur.exists():
        sauvegarde.copier_original(base_utilisateur)
    else:
        sauvegarde.ajouter(base_utilisateur)

    # Le monde : toujours une copie. `reprise` reutilise celle du dernier essai.
    cible = INSTANCE / 'saves' / MONDE_ESSAI
    if args.scenario != 'reprise':
        if cible.exists():
            if cible.parent.resolve() != (INSTANCE / 'saves').resolve() or cible.name != MONDE_ESSAI:
                raise SystemExit('chemin de monde inattendu')
            shutil.rmtree(cible)
        shutil.copytree(INSTANCE / 'saves' / MONDE_SOURCE, cible)
        log(f"monde copie : saves/{MONDE_SOURCE} -> saves/{MONDE_ESSAI}")
    elif not cible.exists():
        raise SystemExit("pas de monde rfx-essai : lancer `essai` d'abord")

    # Crash Assistant : sans lui RUSTFORGE-X abandonne son analyse (ADR-059).
    retires = INSTANCE / 'rfx-essai' / 'retires'
    for jar in sorted((INSTANCE / 'mods').glob('CrashAssistant*.jar')):
        sauvegarde.deplacer(jar, retires / jar.name)
        log(f"mis de cote le temps de l'essai : {jar.name}")

    # Mods mis de cote a la demande (`--retirer`), remis a la fin comme Crash Assistant.
    for motif in args.retirer:
        trouves = sorted((INSTANCE / 'mods').glob(motif))
        if not trouves:
            raise SystemExit(f"--retirer {motif} : aucun jar de mods/ ne correspond")
        for jar in trouves:
            sauvegarde.deplacer(jar, retires / jar.name)
            log(f"mis de cote a la demande le temps de l'essai : {jar.name}")

    # Premier essai : demarrage a froid, sans base d'unites.
    base = INSTANCE / 'rustforgex' / 'cache' / 'workload.db'
    if args.froid and base.exists():
        sauvegarde.deplacer(base, INSTANCE / 'rfx-essai' / 'retires' / 'workload.db')
        log('base des unites mise de cote : demarrage a froid')

    # Demarrage a chaud : la base d'unites d'un essai precedent, installee le temps de
    # l'essai. Sans elle, `reprise` repartirait de la base de l'utilisateur, pas de la notre.
    if args.scenario == 'reprise' or args.base_chaude:
        base_chaude = Path(args.base_chaude) if args.base_chaude else derniere_base()
        base = INSTANCE / 'rustforgex' / 'cache' / 'workload.db'
        if base.exists():
            sauvegarde.deplacer(base, INSTANCE / 'rfx-essai' / 'retires' / 'workload.db')
        shutil.copy2(base_chaude, base)
        sauvegarde.ajouter(base)
        log(f"base d'unites installee : {base_chaude}")

    # Le RUSTFORGE-X courant du depot, a la place de celui de l'instance, le temps de l'essai.
    if args.jar_courant:
        for nom in JARS_RFX:
            neuf = DEPOT / 'build' / 'libs' / nom
            if not neuf.exists():
                raise SystemExit(f"JAR courant absent : {neuf} (./gradlew build)")
            sauvegarde.copier_original(INSTANCE / 'mods' / nom)
            shutil.copy2(neuf, INSTANCE / 'mods' / nom)
            log(f"JAR courant installe : {nom}")

    # Le pilote.
    if not PILOTE.exists():
        raise SystemExit(f"pilote absent : {PILOTE} (cd tools/essai-client/pilote ; gradlew build)")
    destination = INSTANCE / 'mods' / PILOTE.name
    shutil.copy2(PILOTE, destination)
    sauvegarde.ajouter(destination)


def derniere_base() -> Path:
    """La base d'unites du dernier essai complet : un `essai` ou un `film` collecte."""
    bases = sorted((INSTANCE / 'rfx-essai' / 'resultats').glob('*-essai/workload.db'))
    if not bases:
        raise SystemExit("aucune base d'un essai precedent : lancer `essai` d'abord")
    return bases[-1]


def collecter(resultats: Path, avant: set, debut: float) -> dict:
    resultats.mkdir(parents=True, exist_ok=True)
    resume = {'rapports': [], 'crashs': [], 'journaux': []}
    for nom in ('latest.log', 'debug.log'):
        source = INSTANCE / 'logs' / nom
        if source.exists():
            shutil.copy2(source, resultats / nom)
            resume['journaux'].append(nom)
    rapports = INSTANCE / 'rustforgex' / 'reports'
    if rapports.exists():
        for rapport in rapports.glob('*.json'):
            if rapport.stat().st_mtime >= debut:
                shutil.copy2(rapport, resultats / rapport.name)
                resume['rapports'].append(rapport.name)
    base = INSTANCE / 'rustforgex' / 'cache' / 'workload.db'
    if base.exists():
        shutil.copy2(base, resultats / 'workload.db')
    for nom in sorted(crashs(INSTANCE) - avant):
        shutil.copy2(INSTANCE / 'crash-reports' / nom, resultats / nom)
        resume['crashs'].append(nom)
    return resume


def encoder_film(resultats: Path) -> str | None:
    """Assemble les images du film en MP4, puis supprime les images (gros volume)."""
    images = resultats / 'film'
    if not images.exists() or not any(images.glob('f*.png')):
        return None
    if not ENCODEUR.exists():
        raise SystemExit(f"encodeur absent : {ENCODEUR} (voir README, compiler MfEncoder.cs)")
    mp4 = resultats / 'film.mp4'
    sortie = subprocess.run([str(ENCODEUR), str(images), str(mp4), '10', '1280', '720', '2500000'],
                            capture_output=True, text=True, timeout=1800)
    log(f"encodeur : {sortie.stdout.strip()[:200]} {sortie.stderr.strip()[:200]}")
    if mp4.exists() and mp4.stat().st_size > 0:
        shutil.rmtree(images)
        return str(mp4)
    return None


def vider_les_piles(pid: int, resultats: Path) -> None:
    """Avant de tuer un jeu bloque : les piles de ses fils disent ou il attend."""
    jstack = shutil.which('jstack')
    if jstack is None:
        log("jstack introuvable : piles non relevees")
        return
    try:
        sortie = subprocess.run([jstack, '-l', str(pid)], capture_output=True, timeout=60)
    except subprocess.TimeoutExpired:
        log("jstack sans reponse : piles non relevees")
        return
    (resultats / 'piles-blocage.txt').write_bytes(sortie.stdout + sortie.stderr)
    log(f"piles relevees avant l'arret force (code {sortie.returncode})")


def surveiller(processus, resultats: Path, max_s: int) -> str:
    debut = time.time()
    termine = resultats / 'termine.json'
    vu_termine = None
    while True:
        code = processus.poll()
        if code is not None:
            return f"sortie du jeu, code {code}"
        maintenant = time.time()
        if termine.exists() and vu_termine is None:
            vu_termine = maintenant
        # Le jeu doit se fermer seul peu apres son bilan ; sinon il est bloque.
        if vu_termine and maintenant - vu_termine > 180:
            vider_les_piles(processus.pid, resultats)
            processus.kill()
            return 'jeu bloque a la fermeture, tue'
        if maintenant - debut > max_s:
            vider_les_piles(processus.pid, resultats)
            processus.kill()
            return f"limite de {max_s // 60} min depassee, jeu tue"
        time.sleep(5)


# Evenements que le reglage `profile` du JDK active et qui sortent de la mesure : variables
# d'environnement, proprietes et arguments du jeu (jeton compris), processus de la machine.
EVENEMENTS_PERSONNELS = ('jdk.InitialEnvironmentVariable', 'jdk.InitialSystemProperty',
                         'jdk.SystemProcess', 'jdk.JVMInformation')


def ecrire_reglages_jfr(destination):
    """Ecrit le reglage `profile` du JDK du jeu, prive de ce qui decrit la machine."""
    texte = (JAVA.parents[1] / 'lib' / 'jfr' / 'profile.jfc').read_text(encoding='utf-8')
    for nom in EVENEMENTS_PERSONNELS:
        motif = r'(<event name="%s">\s*<setting name="enabled">)true' % re.escape(nom)
        texte, remplacements = re.subn(motif, r'\g<1>false', texte)
        if remplacements != 1:
            raise SystemExit(f"reglage Flight Recorder inattendu : {nom} introuvable")
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(texte, encoding='utf-8')


def main() -> int:
    analyseur = argparse.ArgumentParser()
    analyseur.add_argument('scenario', nargs='?',
                           choices=['essai', 'reprise', 'demarrage', 'film'])
    analyseur.add_argument('--sans-chantier', action='store_true',
                           help='joue dans la grotte du monde de test, sans la plateforme')
    analyseur.add_argument('--base-chaude', metavar='FICHIER',
                           help="workload.db a installer (par defaut, celle du dernier essai pour `reprise`)")
    analyseur.add_argument('--jar-courant', action='store_true',
                           help="installe le RUSTFORGE-X de build/libs le temps de l'essai")
    analyseur.add_argument('--sauts', type=int, default=0,
                           help='sauts de chunk en chunk apres la mesure (generation du monde)')
    analyseur.add_argument('--froid', action='store_true', help='demarrage a froid : sans workload.db')
    analyseur.add_argument('--chauffe', type=int, default=300, help='secondes de chauffe')
    analyseur.add_argument('--profil', type=int, default=60, help='secondes de `/rfx profile`')
    analyseur.add_argument('--max-min', type=int, default=45, help='duree maximale du jeu')
    analyseur.add_argument('--attente-verrou-min', type=int, default=180)
    analyseur.add_argument('--prop', action='append', default=[], metavar='CLE=VALEUR',
                           help='propriete systeme de la JVM (repetable), ex. rustforgex.instrumentation.early_arm=true')
    analyseur.add_argument('--retirer', action='append', default=[], metavar='MOTIF',
                           help="jar de mods/ mis de cote le temps de l'essai (motif glob, repetable), ex. zfastnoise*.jar")
    analyseur.add_argument('--jfr', action='store_true',
                           help="enregistre la JVM du jeu avec Flight Recorder (resultats/essai.jfr)")
    analyseur.add_argument('--dry-run', action='store_true')
    analyseur.add_argument('--restaurer', action='store_true')
    args = analyseur.parse_args()

    racine = INSTANCE / 'rfx-essai'
    if args.restaurer:
        for dossier in sorted((racine / 'sauvegarde').glob('*')):
            Sauvegarde(dossier).restaurer()
        return 0
    if not args.scenario:
        analyseur.error('un scenario est requis')

    horodatage = maintenant()
    resultats = racine / 'resultats' / f'{horodatage}-{args.scenario}'
    proprietes = {
        'rfxessai.scenario': args.scenario,
        'rfxessai.sortie': str(resultats),
        'rfxessai.chauffe': str(args.chauffe),
        'rfxessai.profil': str(args.profil),
        'rfxessai.limite': str(args.max_min * 60 - 120),
        'rfxessai.sauts': str(args.sauts),
    }
    if args.scenario in ('essai', 'film') and not args.sans_chantier:
        if not CHANTIER.exists():
            raise SystemExit(f"chantier absent : {CHANTIER} (python generer_chantier.py)")
        proprietes['rfxessai.chantier'] = str(CHANTIER)
    for prop in args.prop:
        cle, _, valeur = prop.partition('=')
        proprietes[cle] = valeur
    commande = construire_commande(args.scenario, proprietes)
    reglages_jfr = resultats / 'sobre.jfc'
    if args.jfr:
        # L'enregistrement n'est ecrit qu'a la fermeture normale du jeu, pas si on le tue.
        commande[1:1] = ['-XX:FlightRecorderOptions=stackdepth=256',
                         f'-XX:StartFlightRecording=settings={reglages_jfr},disk=true,'
                         f"dumponexit=true,filename={resultats / 'essai.jfr'}"]
    if args.dry_run:
        print(' \\\n  '.join(commande))
        return 0

    prendre_verrou(f"essai client {INSTANCE.name} (scenario {args.scenario}, ~{args.max_min} min max)",
                   args.attente_verrou_min * 60)
    sauvegarde = Sauvegarde(racine / 'sauvegarde' / horodatage)
    if args.jfr:
        ecrire_reglages_jfr(reglages_jfr)
    avant = crashs(INSTANCE)
    debut = time.time()
    verdict = 'non lance'
    try:
        resultats.mkdir(parents=True, exist_ok=True)
        preparer(sauvegarde, args)
        (resultats / 'commande.txt').write_text('\n'.join(commande), encoding='utf-8')
        log('lancement du client')
        with (resultats / 'console.log').open('w', encoding='utf-8', errors='replace') as console:
            processus = subprocess.Popen(commande, cwd=INSTANCE, stdout=console,
                                         stderr=subprocess.STDOUT)
            noter_pid(processus.pid)
            verdict = surveiller(processus, resultats, args.max_min * 60)
        log(verdict)
    finally:
        resume = collecter(resultats, avant, debut)
        sauvegarde.restaurer()
        # Le verrou protege les lancements de Minecraft : l'encodage n'en est pas un.
        liberer_verrou()
        try:
            resume['film'] = encoder_film(resultats)
        except (SystemExit, subprocess.SubprocessError) as e:
            resume['film'] = None
            log(f"film non encode : {e}")
        resume.update({'scenario': args.scenario, 'verdict': verdict,
                       'duree_s': round(time.time() - debut)})
        (resultats / 'resume.json').write_text(json.dumps(resume, indent=2, ensure_ascii=False),
                                               encoding='utf-8')
        liberer_verrou()
    log(f"resultats : {resultats}")
    print(json.dumps(resume, ensure_ascii=False))
    return 0


if __name__ == '__main__':
    sys.exit(main())
