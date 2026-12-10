"""Tests de la surete de `lancer_essai.py` : restauration, verrou, jeu deja ouvert.

Tout se passe dans un dossier temporaire : aucune instance, aucun verrou reel, aucun jeu.

    python -m unittest discover -s tools/essai-client -p "test_*.py"
"""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, str(Path(__file__).parent))
import lancer_essai as essai  # noqa: E402


class Bac(unittest.TestCase):
    def setUp(self):
        dossier = tempfile.TemporaryDirectory()
        self.addCleanup(dossier.cleanup)
        self.racine = Path(dossier.name)
        self.instance = self.racine / 'instance'
        (self.instance / 'mods').mkdir(parents=True)
        for nom, valeur in (('INSTANCE', self.instance), ('VERROU', self.racine / 'verrou.txt'),
                            ('FILE', self.racine / 'file.txt'), ('ATTENTE_S', 0),
                            ('DELAI_RELECTURE_S', 0)):
            patch = mock.patch.object(essai, nom, valeur)
            patch.start()
            self.addCleanup(patch.stop)
        patch = mock.patch.object(essai, 'processus_java', lambda: [])
        patch.start()
        self.addCleanup(patch.stop)
        patch = mock.patch.object(essai, 'log', lambda message: None)
        patch.start()
        self.addCleanup(patch.stop)

    def ecrire(self, nom: str, contenu: str) -> Path:
        chemin = self.instance / nom
        chemin.parent.mkdir(parents=True, exist_ok=True)
        chemin.write_text(contenu, encoding='utf-8')
        return chemin

    def sauvegarde(self, nom: str) -> essai.Sauvegarde:
        return essai.Sauvegarde(self.instance / 'rfx-essai' / 'sauvegarde' / nom)


class LancementEnParallele(Bac):
    def test_la_ligne_d_une_autre_session_n_est_ni_marquee_ni_effacee(self):
        nous = f'RUSTFORGE-X - essai - {essai.JETON}'
        voisine = 'AXIONENGINE - EN PARALLELE - GameTests'
        essai.VERROU.write_text(f'{nous}\n{voisine}\n', encoding='utf-8')

        essai.noter_pid(42)
        self.assertEqual(essai.lire(essai.VERROU).splitlines(),
                         [f'{nous} — pid 42', voisine])

        essai.liberer_verrou()
        self.assertEqual(essai.lire(essai.VERROU).splitlines(), [voisine])


class VerrouEtranger(Bac):
    def test_une_ligne_ecrite_dans_un_autre_encodage_reste_intacte(self):
        nous = f'RUSTFORGE-X - essai - {essai.JETON}'
        voisine = 'AXIONENGINE EN PARALL\u00c8LE'.encode('cp1252')
        essai.VERROU.write_bytes(nous.encode('utf-8') + b'\r\n' + voisine + b'\r\n')

        essai.noter_pid(7)
        essai.liberer_verrou()

        self.assertEqual(essai.VERROU.read_bytes().splitlines(), [voisine])


class RestaurationBornee(Bac):
    def test_un_journal_copie_d_ailleurs_ne_touche_rien_hors_de_l_instance(self):
        dehors = self.racine / 'vrai-modpack'
        dehors.mkdir()
        vrai = dehors / 'options.txt'
        vrai.write_text('original', encoding='utf-8')
        ancien = self.ecrire('rfx-essai/sauvegarde/s1/options.txt', 'perime')
        sauvegarde = self.sauvegarde('s1')
        sauvegarde.actions = [
            {'type': 'copie', 'source': str(vrai), 'sauvegarde': str(ancien)},
            {'type': 'ajoute', 'chemin': str(self.instance / '..' / 'vrai-modpack' / 'options.txt')},
        ]

        self.assertFalse(sauvegarde.restaurer())

        self.assertEqual(vrai.read_text(encoding='utf-8'), 'original')
        self.assertEqual(len(sauvegarde.actions), 2)


class InstanceReelle(Bac):
    def test_une_instance_curseforge_est_refusee(self):
        reelles = self.racine / 'curseforge' / 'Instances'
        for instance in (reelles / 'Pack', reelles / 'Pack' / '..' / 'Autre', reelles):
            with mock.patch.object(essai, 'INSTANCES_REELLES', reelles), \
                    mock.patch.object(essai, 'INSTANCE', instance):
                self.assertRaises(SystemExit, essai.refuser_instance_reelle)

    def test_une_copie_hors_de_curseforge_est_acceptee(self):
        with mock.patch.object(essai, 'INSTANCES_REELLES',
                               self.racine / 'curseforge' / 'Instances'):
            essai.refuser_instance_reelle()


class JarAbsent(Bac):
    def test_un_jar_absent_de_l_instance_est_retire_a_la_fin(self):
        depot = self.racine / 'depot'
        (depot / 'build' / 'libs').mkdir(parents=True)
        for nom in essai.JARS_RFX:
            (depot / 'build' / 'libs' / nom).write_text('neuf', encoding='utf-8')
        sauvegarde = self.sauvegarde('s1')
        with mock.patch.object(essai, 'DEPOT', depot):
            essai.installer_jars_courants(sauvegarde)
        self.assertTrue(all((self.instance / 'mods' / n).exists() for n in essai.JARS_RFX))

        self.assertTrue(sauvegarde.restaurer())
        self.assertFalse(any((self.instance / 'mods' / n).exists() for n in essai.JARS_RFX))


class Restauration(Bac):
    def test_une_restauration_ratee_reste_au_journal(self):
        options = self.ecrire('options.txt', 'a')
        autre = self.ecrire('autre.txt', 'x')
        sauvegarde = self.sauvegarde('s1')
        sauvegarde.copier_original(options)
        sauvegarde.copier_original(autre)
        options.write_text('modifie', encoding='utf-8')
        autre.write_text('modifie', encoding='utf-8')
        copie = essai.shutil.copy2

        def verrouille(source, cible):
            if Path(cible) == options:
                raise PermissionError('verrouille')
            return copie(source, cible)

        with mock.patch.object(essai.shutil, 'copy2', verrouille):
            self.assertFalse(sauvegarde.restaurer())
        self.assertEqual(autre.read_text(encoding='utf-8'), 'x', 'le reste est remis')
        journal = json.loads(sauvegarde.fichier.read_text(encoding='utf-8'))
        self.assertEqual([a['source'] for a in journal], [str(options)])
        self.assertTrue(essai.Sauvegarde(sauvegarde.dossier).restaurer(), 'rejouable')
        self.assertEqual(options.read_text(encoding='utf-8'), 'a')

    def test_un_echec_bloque_les_actions_plus_anciennes_du_meme_fichier(self):
        base = self.ecrire('workload.db', 'utilisateur')
        sauvegarde = self.sauvegarde('s1')
        sauvegarde.copier_original(base)
        sauvegarde.deplacer(base, self.instance / 'retires' / 'workload.db')
        sauvegarde.ajouter(base)
        base.write_text('essai', encoding='utf-8')
        with mock.patch.object(Path, 'unlink', side_effect=PermissionError('verrouille')):
            self.assertFalse(sauvegarde.restaurer())
        self.assertEqual(len(sauvegarde.actions), 3, 'rien de plus ancien n a ete rejoue')
        self.assertTrue(sauvegarde.restaurer())
        self.assertEqual(base.read_text(encoding='utf-8'), 'utilisateur')

    def test_un_fichier_deplace_disparu_est_un_echec(self):
        jar = self.ecrire('mods/a.jar', 'a')
        sauvegarde = self.sauvegarde('s1')
        cible = self.instance / 'retires' / 'a.jar'
        sauvegarde.deplacer(jar, cible)
        cible.unlink()
        self.assertFalse(sauvegarde.restaurer())

    def test_deplacer_n_ecrase_pas(self):
        jar = self.ecrire('mods/a.jar', 'neuf')
        occupe = self.ecrire('retires/a.jar', 'ancien')
        with self.assertRaises(SystemExit):
            self.sauvegarde('s1').deplacer(jar, occupe)
        self.assertEqual(occupe.read_text(encoding='utf-8'), 'ancien')

    def test_tout_restaurer_va_de_la_plus_recente_a_la_plus_ancienne(self):
        options = self.ecrire('options.txt', 'original')
        premiere = self.sauvegarde('2026-01-01')
        premiere.copier_original(options)
        options.write_text('essai 1', encoding='utf-8')
        seconde = self.sauvegarde('2026-01-02')
        seconde.copier_original(options)
        options.write_text('essai 2', encoding='utf-8')
        self.assertEqual(essai.tout_restaurer(), 0)
        self.assertEqual(options.read_text(encoding='utf-8'), 'original')
        self.assertEqual(essai.sauvegardes_en_attente(), [])

    def test_tout_restaurer_refuse_sous_un_verrou_ou_un_jeu(self):
        essai.VERROU.write_text('AUTRE — essai', encoding='utf-8')
        with self.assertRaises(SystemExit):
            essai.tout_restaurer()
        essai.VERROU.write_text('', encoding='utf-8')
        ouvert = [(7, f'javaw.exe --gameDir "{str(self.instance).upper()}"')]
        with mock.patch.object(essai, 'processus_java', lambda: ouvert):
            with self.assertRaises(SystemExit):
                essai.tout_restaurer()

    def test_sans_reponse_sur_les_processus_rien_ne_se_fait(self):
        def echec():
            raise subprocess.TimeoutExpired('powershell', 60)

        with mock.patch.object(essai, 'processus_java', echec):
            with self.assertRaises(SystemExit):
                essai.exiger_instance_fermee()


class Verrou(Bac):
    AUTRE = 'RUSTFORGE-X — GameTests — 10:00 — [jeton 1-abc]'

    def test_le_verrou_d_une_autre_session_du_projet_n_est_pas_vide(self):
        essai.VERROU.write_text(self.AUTRE + '\n', encoding='utf-8')
        essai.liberer_verrou()
        essai.noter_pid(5)
        self.assertEqual(essai.lire(essai.VERROU), self.AUTRE)

    def test_on_attend_derriere_une_autre_session_du_projet(self):
        essai.FILE.write_text(self.AUTRE + '\n', encoding='utf-8')
        with self.assertRaises(SystemExit):
            essai.prendre_verrou('essai', -1)
        self.assertEqual(essai.lignes_file(), [self.AUTRE], 'seule notre ligne est retiree')
        self.assertEqual(essai.lire(essai.VERROU), '')

    def test_une_inscription_faite_a_la_main_est_reprise(self):
        essai.FILE.write_text('RUSTFORGE-X — essai — 09:00\nAUTRE — essai\n', encoding='utf-8')
        essai.prendre_verrou('essai', 5)
        self.assertIn(essai.JETON, essai.lire(essai.VERROU))
        self.assertEqual(essai.lignes_file(), ['AUTRE — essai'])
        essai.liberer_verrou()
        self.assertEqual(essai.lire(essai.VERROU), '')


class Deroulement(Bac):
    def derouler(self):
        args = SimpleNamespace(scenario='essai', jfr=False, max_min=1)
        resultats = self.instance / 'rfx-essai' / 'resultats' / 'h'
        return essai.derouler(args, ['rien'], resultats, 'h', resultats / 'sobre.jfc')

    def setUp(self):
        super().setUp()
        essai.VERROU.write_text(f'RUSTFORGE-X — essai — {essai.JETON}\n', encoding='utf-8')

    def test_un_essai_refuse_une_sauvegarde_en_attente_et_rend_le_verrou(self):
        self.sauvegarde('avant').ajouter(self.instance / 'x')
        with self.assertRaises(SystemExit):
            self.derouler()
        self.assertEqual(essai.lire(essai.VERROU), '')

    def test_un_echec_de_preparation_restaure_et_rend_le_verrou(self):
        options = self.ecrire('options.txt', 'original')

        def casse(sauvegarde, args):
            sauvegarde.copier_original(options)
            options.write_text('modifie', encoding='utf-8')
            raise RuntimeError('casse')

        with mock.patch.object(essai, 'preparer', casse):
            with self.assertRaises(RuntimeError):
                self.derouler()
        self.assertEqual(options.read_text(encoding='utf-8'), 'original')
        self.assertEqual(essai.lire(essai.VERROU), '')

    def test_un_jeu_qui_ne_s_arrete_pas_garde_le_verrou_et_l_instance(self):
        options = self.ecrire('options.txt', 'original')

        def prepare(sauvegarde, args):
            sauvegarde.copier_original(options)
            options.write_text('modifie', encoding='utf-8')

        immortel = SimpleNamespace(pid=9, poll=lambda: None, kill=lambda: None,
                                   wait=mock.Mock(side_effect=subprocess.TimeoutExpired('j', 60)))
        with mock.patch.object(essai, 'preparer', prepare), \
                mock.patch.object(essai.subprocess, 'Popen', return_value=immortel), \
                mock.patch.object(essai, 'surveiller', side_effect=KeyboardInterrupt):
            with self.assertRaises(KeyboardInterrupt):
                self.derouler()
        self.assertEqual(options.read_text(encoding='utf-8'), 'modifie')
        self.assertIn(essai.JETON, essai.lire(essai.VERROU))


if __name__ == '__main__':
    unittest.main()
