"""Tests de `patch_mixin.py`, sur des JAR fabriques dans un dossier temporaire."""
import contextlib
import io
import json
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import patch_mixin  # noqa: E402

CONFIG = 'm.mixins.json'


class Patch(unittest.TestCase):
    def setUp(self):
        dossier = tempfile.TemporaryDirectory()
        self.addCleanup(dossier.cleanup)
        self.instance = Path(dossier.name)
        (self.instance / 'mods').mkdir()
        self.jar = self.instance / 'mods' / 'a.jar'
        self.ecrire('v1')
        silence = contextlib.redirect_stdout(io.StringIO())
        silence.__enter__()
        self.addCleanup(silence.__exit__, None, None, None)

    def ecrire(self, version):
        with zipfile.ZipFile(self.jar, 'w') as z:
            z.writestr(CONFIG, json.dumps({'mixins': ['A', 'B', 'C']}))
            z.writestr('X.class', version)

    def lu(self):
        with zipfile.ZipFile(self.jar) as z:
            return json.loads(z.read(CONFIG))['mixins'], z.read('X.class').decode()

    def patcher(self, *noms):
        return patch_mixin.patcher(self.instance, 'a.jar', CONFIG, list(noms))

    def test_un_second_patch_garde_le_premier(self):
        self.patcher('A')
        self.patcher('B')
        self.assertEqual(self.lu()[0], ['C'])
        self.assertEqual(patch_mixin.lire_journal(self.instance)[0]['retires'], ['A', 'B'])
        self.assertTrue(patch_mixin.restaurer(self.instance))
        self.assertEqual(self.lu()[0], ['A', 'B', 'C'])

    def test_un_jar_mis_a_jour_n_est_pas_remplace_par_l_ancien(self):
        self.patcher('A')
        self.ecrire('v2')
        self.assertTrue(patch_mixin.restaurer(self.instance))
        self.assertEqual(self.lu(), (['A', 'B', 'C'], 'v2'))

    def test_patcher_une_mise_a_jour_en_fait_le_nouvel_original(self):
        self.patcher('A')
        self.ecrire('v2')
        self.patcher('B')
        self.assertEqual(self.lu(), (['A', 'C'], 'v2'))
        self.assertTrue(patch_mixin.restaurer(self.instance))
        self.assertEqual(self.lu(), (['A', 'B', 'C'], 'v2'))
        ancien = patch_mixin.dossier_essai(self.instance) / 'a.jar.ancien-1'
        self.assertTrue(ancien.exists(), "l'ancien original est garde")

    def test_un_jar_disparu_n_est_pas_recree(self):
        self.patcher('A')
        self.jar.rename(self.jar.with_name('a-2.jar'))
        self.assertFalse(patch_mixin.restaurer(self.instance))
        self.assertFalse(self.jar.exists())
        self.assertEqual(len(patch_mixin.lire_journal(self.instance)), 1)

    def test_un_original_absent_garde_le_journal(self):
        self.patcher('A')
        (patch_mixin.dossier_essai(self.instance) / 'a.jar').unlink()
        self.assertFalse(patch_mixin.restaurer(self.instance))
        self.assertEqual(len(patch_mixin.lire_journal(self.instance)), 1)


if __name__ == '__main__':
    unittest.main()
