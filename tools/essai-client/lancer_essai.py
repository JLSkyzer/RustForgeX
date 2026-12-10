"""Lance un essai de RUSTFORGE-X dans la copie d'un modpack, sans intervention.

Usage :
    python lancer_essai.py essai    [--froid] [--chauffe 300] [--max-min 45]
    python lancer_essai.py reprise  [--chauffe 60]
    python lancer_essai.py demarrage --chauffe 30
    python lancer_essai.py deux-mondes --chauffe 60  (quitte le monde et le rouvre)
    python lancer_essai.py film                     (filme le chantier, encode un MP4)
    python lancer_essai.py --dry-run essai          (affiche la commande, ne lance rien)
    python lancer_essai.py --restaurer              (annule les changements d'un essai interrompu)

Un essai ne demarre pas tant qu'une sauvegarde attend d'etre restauree, ni quand un jeu est
deja ouvert sur l'instance ; `--restaurer` refuse aussi de passer sous un jeu ou un verrou pris.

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

La restauration et la liberation du verrou se font meme en cas d'erreur. Seule exception : si le
jeu lance ne peut pas etre arrete, rien n'est restaure sous lui et le verrou reste pris.
"""
import argparse
import json
import os
import re
import secrets
import shutil
import subprocess
import sys
import time
from datetime import datetime
from pathlib import Path

# Rien de personnel dans le code : tout part du dossier de l'utilisateur de la session, et
# l'instance se change par la variable d'environnement RFX_INSTANCE.
# Un essai ne tourne JAMAIS sur une instance CurseForge : ce sont de vrais modpacks. Il lui
# faut une copie, a cote du depot par defaut.
MAISON = Path.home()
INSTALL = MAISON / 'curseforge' / 'minecraft' / 'Install'
INSTANCES_REELLES = MAISON / 'curseforge' / 'minecraft' / 'Instances'
INSTANCE = Path(os.environ.get('RFX_INSTANCE')
                or Path(__file__).resolve().parents[3] / 'RFX-Instance-Essai')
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
# Distingue ce processus d'une autre session du meme projet, au verrou comme dans la file.
MARQUE_JETON = '[jeton '
JETON = f'{MARQUE_JETON}{os.getpid()}-{secrets.token_hex(3)}]'
ATTENTE_S = 30
DELAI_RELECTURE_S = 2

# -Xmx : ce que le profil CurseForge du modpack alloue ; a 8G, un essai a fini en
# OutOfMemoryError (2026-12-10).
JVM = ['-Xms2G', '-Xmx10G', '-Xss1M', '-XX:+UseG1GC', '-XX:+ParallelRefProcEnabled',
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

# Le verrou et la file sont partages : une autre session peut y ecrire en ANSI. Ses octets
# sont relus et recrits tels quels plutot que de faire echouer la liberation.
ETRANGERS = 'surrogateescape'


def lire(chemin: Path) -> str:
    try:
        return chemin.read_text(encoding='utf-8', errors=ETRANGERS).strip()
    except FileNotFoundError:
        return ''


def est_a_nous(ligne: str) -> bool:
    """La ligne porte le jeton de ce processus : une autre session du meme projet en a un autre."""
    return JETON in ligne


def inscription_utilisable(ligne: str) -> bool:
    """Notre inscription, ou une inscription du projet faite a la main (sans jeton)."""
    return est_a_nous(ligne) or (ligne.startswith(PROJET) and MARQUE_JETON not in ligne)


def lignes_file() -> list:
    return [ligne for ligne in lire(FILE).splitlines() if ligne.strip()]


def prendre_verrou(libelle: str, attente_max_s: int) -> None:
    """Prend le verrou quand il est vide et que l'on est en tete de la file."""
    debut = time.time()
    while True:
        plein = lire(VERROU)
        file = lignes_file()
        if not plein and (not file or inscription_utilisable(file[0])):
            # L'heure est celle de la PRISE, pas de l'inscription : les autres sessions s'en
            # servent pour estimer ma fin. Re-test « fichier vide » juste avant d'ecrire, puis
            # relecture : deux sessions qui ecrivent ensemble n'en gardent qu'une.
            ma_ligne = f"{PROJET} — {libelle} — {datetime.now():%H:%M} — {JETON}"
            if not lire(VERROU):
                VERROU.write_text(ma_ligne + '\n', encoding='utf-8', errors=ETRANGERS)
                time.sleep(DELAI_RELECTURE_S)
                if est_a_nous(lire(VERROU)):
                    retirer_de_la_file()
                    log(f"verrou pris : {ma_ligne}")
                    return
        elif not any(inscription_utilisable(ligne) for ligne in file):
            with FILE.open('a', encoding='utf-8', errors=ETRANGERS) as f:
                f.write(f"{PROJET} — {libelle} — {datetime.now():%H:%M} — {JETON}" + '\n')
            log(f"verrou pris par « {plein[:90]} » : inscrit dans la file")
        if time.time() - debut > attente_max_s:
            retirer_de_la_file()
            raise SystemExit(f"verrou toujours pris apres {attente_max_s} s : {plein}")
        time.sleep(ATTENTE_S)


def retirer_de_la_file() -> None:
    """Retire notre inscription, et elle seule : la notre, sinon celle faite a la main."""
    lignes = lignes_file()
    for convient in (est_a_nous, inscription_utilisable):
        trouvee = next((i for i, ligne in enumerate(lignes) if convient(ligne)), None)
        if trouvee is not None:
            del lignes[trouvee]
            FILE.write_text(''.join(ligne + '\n' for ligne in lignes), encoding='utf-8',
                            errors=ETRANGERS)
            return


def noter_pid(pid: int) -> None:
    lignes = lire(VERROU).splitlines()
    if any(map(est_a_nous, lignes)):
        VERROU.write_text(''.join(
            (f"{ligne} — pid {pid}" if est_a_nous(ligne) else ligne) + '\n'
            for ligne in lignes), encoding='utf-8', errors=ETRANGERS)


def liberer_verrou() -> None:
    """Retire notre ligne du verrou, et elle seule : une session lancee en parallele garde
    la sienne."""
    lignes = lire(VERROU).splitlines()
    if any(map(est_a_nous, lignes)):
        VERROU.write_text(''.join(ligne + '\n' for ligne in lignes if not est_a_nous(ligne)),
                          encoding='utf-8', errors=ETRANGERS)
        log('verrou libere')


# ---------------------------------------------------------------- jeu deja ouvert

def processus_java() -> list:
    """Les JVM de la machine : (pid, ligne de commande)."""
    requete = ("Get-CimInstance Win32_Process -Filter \"Name='java.exe' or Name='javaw.exe'\" | "
               'ForEach-Object { "$($_.ProcessId)`t$($_.CommandLine)" }')
    sortie = subprocess.run(['powershell', '-NoProfile', '-Command', requete],
                            capture_output=True, text=True, errors='replace', timeout=60,
                            check=True)
    resultat = []
    for ligne in sortie.stdout.splitlines():
        pid, separateur, commande = ligne.partition('\t')
        if separateur and pid.strip().isdigit():
            resultat.append((int(pid), commande))
    return resultat


def jeux_ouverts() -> list:
    """Les PID des JVM qui nomment l'instance. Une erreur de lecture remonte : sans reponse,
    rien ne dit que l'instance est libre."""
    cherche = str(INSTANCE).replace('/', '\\').lower()
    return [pid for pid, commande in processus_java()
            if cherche in commande.replace('/', '\\').lower()]


def exiger_instance_fermee() -> None:
    try:
        ouverts = jeux_ouverts()
    except (OSError, subprocess.SubprocessError) as e:
        raise SystemExit(f"impossible de savoir si un jeu est ouvert sur l'instance : {e}")
    if ouverts:
        raise SystemExit(f"un jeu est ouvert sur l'instance (pid {ouverts}) : rien n'est touche")


def refuser_instance_reelle() -> None:
    reelles = INSTANCES_REELLES.resolve()
    instance = INSTANCE.resolve()
    if instance == reelles or reelles in instance.parents:
        raise SystemExit(f"refus : {INSTANCE} est une vraie instance CurseForge ; "
                         "copier le modpack ailleurs et pointer RFX_INSTANCE sur la copie")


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
        if cible.exists():
            raise SystemExit(f"destination deja occupee, rien n'est ecrase : {cible}")
        # Consigne avant de deplacer : un arret entre les deux ne laisse rien d'inconnu.
        self.actions.append({'type': 'deplace', 'origine': str(source), 'actuel': str(cible)})
        self._ecrire()
        shutil.move(str(source), str(cible))

    def ajouter(self, chemin: Path) -> None:
        """A appeler AVANT de creer le fichier."""
        self.actions.append({'type': 'ajoute', 'chemin': str(chemin)})
        self._ecrire()

    @staticmethod
    def _defaire(action: dict) -> None:
        # Un journal copie avec une instance porte les chemins de l'original : rien ne se
        # defait hors de l'instance visee.
        racine = INSTANCE.resolve()
        for cle in ('source', 'sauvegarde', 'origine', 'actuel', 'chemin'):
            if cle in action and racine not in Path(action[cle]).resolve().parents:
                raise OSError(f"chemin hors de l'instance {INSTANCE} : {action[cle]}")
        if action['type'] == 'copie':
            shutil.copy2(action['sauvegarde'], action['source'])
        elif action['type'] == 'deplace':
            actuel, origine = Path(action['actuel']), Path(action['origine'])
            if actuel.exists():
                shutil.move(str(actuel), str(origine))
            elif not origine.exists():
                raise OSError(f"introuvable a ses deux emplacements : {origine}")
        elif action['type'] == 'ajoute':
            Path(action['chemin']).unlink(missing_ok=True)
        else:
            raise OSError(f"action inconnue : {action['type']}")

    @staticmethod
    def _cible(action: dict) -> str:
        return action.get('source') or action.get('origine') or action.get('chemin') or ''

    def restaurer(self) -> bool:
        """Defait les actions, de la derniere a la premiere. Celles qui echouent restent au
        journal, avec les actions plus anciennes sur le meme fichier : les rejouer apres coup
        dans le desordre detruirait ce qui a ete remis. Rend `True` si tout est defait."""
        restantes = []
        bloques = set()
        for action in reversed(self.actions):
            cible = self._cible(action)
            if cible in bloques:
                restantes.append(action)
                continue
            try:
                self._defaire(action)
            except OSError as e:
                log(f"restauration impossible pour {action} : {e}")
                restantes.append(action)
                bloques.add(cible)
        self.actions = list(reversed(restantes))
        self._ecrire()
        if self.actions:
            log(f"RESTAURATION INCOMPLETE : {len(self.actions)} action(s) en attente dans "
                f"{self.fichier} ; fermer ce qui bloque puis relancer --restaurer")
            return False
        log('instance restauree')
        return True


def sauvegardes_en_attente() -> list:
    """Les sauvegardes qui ont encore des actions a defaire, de la plus ancienne a la plus
    recente. Un journal illisible compte comme en attente."""
    en_attente = []
    for journal in sorted((INSTANCE / 'rfx-essai' / 'sauvegarde').glob('*/actions.json')):
        try:
            if json.loads(journal.read_text(encoding='utf-8')):
                en_attente.append(journal.parent)
        except (OSError, ValueError):
            en_attente.append(journal.parent)
    return en_attente


def tout_restaurer() -> int:
    """`--restaurer` : de la plus recente a la plus ancienne, et arret au premier echec."""
    verrou = lire(VERROU)
    if verrou:
        raise SystemExit(f"verrou pris, un essai tourne peut-etre : {verrou}\n"
                         "S'il est abandonne, le vider a la main puis relancer --restaurer.")
    exiger_instance_fermee()
    for dossier in reversed(sauvegardes_en_attente()):
        try:
            complete = Sauvegarde(dossier).restaurer()
        except (OSError, ValueError) as e:
            log(f"journal illisible : {dossier} ({e})")
            complete = False
        if not complete:
            return 1
    return 0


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
    retires = INSTANCE / 'rfx-essai' / 'retires' / sauvegarde.dossier.name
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
        sauvegarde.deplacer(base, retires / 'workload.db')
        log('base des unites mise de cote : demarrage a froid')

    # Demarrage a chaud : la base d'unites d'un essai precedent, installee le temps de
    # l'essai. Sans elle, `reprise` repartirait de la base de l'utilisateur, pas de la notre.
    if args.scenario == 'reprise' or args.base_chaude:
        base_chaude = Path(args.base_chaude) if args.base_chaude else derniere_base()
        base = INSTANCE / 'rustforgex' / 'cache' / 'workload.db'
        if base.exists():
            sauvegarde.deplacer(base, retires / 'workload-avant-base-chaude.db')
        sauvegarde.ajouter(base)
        shutil.copy2(base_chaude, base)
        log(f"base d'unites installee : {base_chaude}")

    # Le RUSTFORGE-X courant du depot, a la place de celui de l'instance, le temps de l'essai.
    if args.jar_courant:
        installer_jars_courants(sauvegarde)

    # Le pilote.
    if not PILOTE.exists():
        raise SystemExit(f"pilote absent : {PILOTE} (cd tools/essai-client/pilote ; gradlew build)")
    destination = INSTANCE / 'mods' / PILOTE.name
    sauvegarde.ajouter(destination)
    shutil.copy2(PILOTE, destination)


def installer_jars_courants(sauvegarde: Sauvegarde) -> None:
    for nom in JARS_RFX:
        neuf = DEPOT / 'build' / 'libs' / nom
        if not neuf.exists():
            raise SystemExit(f"JAR courant absent : {neuf} (./gradlew build)")
        destination = INSTANCE / 'mods' / nom
        if destination.exists():
            sauvegarde.copier_original(destination)
        else:
            sauvegarde.ajouter(destination)
        shutil.copy2(neuf, destination)
        log(f"JAR courant installe : {nom}")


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


def tuer_apres_releve(processus, resultats: Path) -> None:
    try:
        vider_les_piles(processus.pid, resultats)
    except OSError as e:
        log(f"piles non relevees : {e}")
    finally:
        processus.kill()


def arreter(processus) -> bool:
    """S'assure que le jeu que nous avons lance est termine. `False` s'il ne l'est pas."""
    if processus is None or processus.poll() is not None:
        return True
    try:
        processus.kill()
        processus.wait(timeout=60)
    except (OSError, subprocess.TimeoutExpired) as e:
        log(f"le jeu lance (pid {processus.pid}) ne s'arrete pas : {e}")
    return processus.poll() is not None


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
            tuer_apres_releve(processus, resultats)
            return 'jeu bloque a la fermeture, tue'
        if maintenant - debut > max_s:
            tuer_apres_releve(processus, resultats)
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
                           choices=['essai', 'reprise', 'demarrage', 'film', 'deux-mondes'])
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
        return tout_restaurer()
    refuser_instance_reelle()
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
    return derouler(args, commande, resultats, horodatage, reglages_jfr)


def derouler(args, commande: list, resultats: Path, horodatage: str, reglages_jfr: Path) -> int:
    """L'essai, verrou deja pris. Il le libere, sauf si le jeu lance refuse de s'arreter."""
    sauvegarde = None
    processus = None
    avant = set()
    debut = time.time()
    verdict = 'non lance'
    resume = {'rapports': [], 'crashs': [], 'journaux': []}
    restauree = True
    try:
        exiger_instance_fermee()
        en_attente = sauvegardes_en_attente()
        if en_attente:
            raise SystemExit(f"{len(en_attente)} sauvegarde(s) non restauree(s) : lancer "
                             f"--restaurer d'abord ({en_attente[-1]})")
        sauvegarde = Sauvegarde(INSTANCE / 'rfx-essai' / 'sauvegarde' / horodatage)
        if args.jfr:
            ecrire_reglages_jfr(reglages_jfr)
        avant = crashs(INSTANCE)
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
        if not arreter(processus):
            log("RIEN n'est restaure sous un jeu en marche, et le verrou reste pris : "
                'arreter le jeu, vider le verrou, puis --restaurer')
            restauree = False
        else:
            try:
                if processus is not None:
                    try:
                        resume = collecter(resultats, avant, debut)
                    except OSError as e:
                        log(f"collecte incomplete : {e}")
                if sauvegarde is not None:
                    restauree = sauvegarde.restaurer()
            finally:
                # Le verrou protege les lancements de Minecraft : l'encodage n'en est pas un.
                liberer_verrou()

    try:
        resume['film'] = encoder_film(resultats)
    except (SystemExit, OSError, subprocess.SubprocessError) as e:
        resume['film'] = None
        log(f"film non encode : {e}")
    resume.update({'scenario': args.scenario, 'verdict': verdict,
                   'duree_s': round(time.time() - debut), 'restauree': restauree})
    (resultats / 'resume.json').write_text(json.dumps(resume, indent=2, ensure_ascii=False),
                                           encoding='utf-8')
    log(f"resultats : {resultats}")
    print(json.dumps(resume, ensure_ascii=False))
    return 0 if restauree else 1


if __name__ == '__main__':
    sys.exit(main())
