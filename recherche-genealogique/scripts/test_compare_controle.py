import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import compare_controle


class CompareControleTest(unittest.TestCase):
    def test_row_key_preserve_id_et_hash_sans_chemin(self):
        self.assertEqual(compare_controle.row_key({'id': 42}), 42)
        row = {'type': 'fichier_manquant', 'source_id': 9, 'path': 'C:/sensible/acte.jpg'}
        key = compare_controle.row_key(row)
        self.assertTrue(key.startswith('fichier_manquant:'))
        self.assertNotIn('sensible', key)
        self.assertEqual(key, compare_controle.row_key(dict(row)))
        self.assertNotEqual(key, compare_controle.row_key({**row, 'path': 'C:/sensible/autre.jpg'}))

    def test_sorted_ids_melange_nombres_et_empreintes(self):
        self.assertEqual(compare_controle.sorted_ids({'b', 3, 'a', 1}), [1, 3, 'a', 'b'])

    def test_main_accepte_les_alertes_sans_id(self):
        old = {
            'issues': [{'type': 'relation_sans_preuve', 'id': 1, 'priority': 'sans_indice'}],
            'total': 1, 'counts': {}, 'priorites_relations': {},
        }
        new = {
            'issues': [
                {'type': 'relation_sans_preuve', 'id': 1, 'priority': 'sans_indice'},
                {'type': 'fichier_manquant', 'source_id': 9,
                 'path': 'C:/sensible/acte.jpg', 'label': 'Acte sensible'},
            ],
            'total': 2, 'counts': {'fichier_manquant': 1}, 'priorites_relations': {},
        }
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            old_path, new_path, output = root / 'old.json', root / 'new.json', root / 'out.json'
            old_path.write_text(json.dumps(old), encoding='utf-8')
            new_path.write_text(json.dumps(new), encoding='utf-8')
            argv = ['compare_controle.py', str(old_path), str(new_path), str(output)]
            with mock.patch.object(sys, 'argv', argv), contextlib.redirect_stdout(io.StringIO()):
                compare_controle.main()
            result = json.loads(output.read_text(encoding='utf-8'))
        self.assertEqual(result['missing_id_counts'], {'old': 0, 'new': 1})
        comparison = result['comparisons']['issues:fichier_manquant']
        self.assertEqual((comparison['old'], comparison['new']), (0, 1))
        self.assertEqual(len(comparison['added']), 1)
        self.assertTrue(comparison['added'][0].startswith('fichier_manquant:'))
        self.assertNotIn('C:/sensible', json.dumps(result['comparisons']))
        self.assertNotIn('path', result['new_issue_details'][0])


if __name__ == '__main__':
    unittest.main()
