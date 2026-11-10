import hashlib,json,tempfile,unittest,zipfile
from pathlib import Path
from PIL import Image
import evaluate
import generate_fixtures

HERE=Path(__file__).resolve().parent
class RegressionTests(unittest.TestCase):
    def evaluate(self,path):
        case=json.loads((HERE/'manifest.json').read_text(encoding='utf-8'))['cases'][0]
        return evaluate.evaluate(HERE/'manifest.json','inherited_layout',path,case['source_sha256'])
    def test_reference_identity_roundtrip(self):
        result=self.evaluate(HERE/'references/inherited_layout.libreoffice.pdf')
        self.assertEqual(result['status'],'regression_pass')
        self.assertFalse(result['fidelity_certified'])
        self.assertEqual(result['pixel_metrics'][0]['mean_absolute_rgb_fraction'],0)
    def test_known_bad_render_is_rejected(self):
        result=self.evaluate(HERE/'references/inherited_layout.known_bad.pdf')
        self.assertEqual(result['status'],'fail')
        self.assertIn('page_1:geometry',result['failures'])
        self.assertTrue(any('missing_text' in f for f in result['failures']))
        self.assertIn('page_1:pixel_regression',result['failures'])
    def test_source_identity_rejects_wrong_binding(self):
        with self.assertRaisesRegex(ValueError,'Source identity'):
            evaluate.evaluate(HERE/'manifest.json','inherited_layout',HERE/'references/inherited_layout.libreoffice.pdf','0'*64)
    def test_page_count_and_missing_text(self):
        self.assertIn('page_count',evaluate.checks([{'size_points':[720,540]}],[]))
        result=evaluate.checks([{'size_points':[720,540],'required_text':['中文']}],[{'size_points':[720,540],'text':'English'}])
        self.assertEqual(result,['page_1:missing_text:中文'])
    def test_geometry_tolerance(self):
        self.assertEqual(evaluate.checks([{'size_points':[720,540]}],[{'size_points':[720.01,540],'text':''}]),[])
    def test_pixels_detect_shift_and_size(self):
        first=Image.new('RGB',(10,10),'white');second=first.copy();second.putpixel((0,0),(0,0,0))
        self.assertGreater(evaluate.pixel_difference(first,second)['changed_pixel_fraction'],0)
        self.assertFalse(evaluate.pixel_difference(first,Image.new('RGB',(5,5)))['comparable'])
    def test_manifest_paths_reject_escape(self):
        for name in ['../x','/x','']:
            with self.assertRaises(ValueError):evaluate.artifact(HERE,name)
    def test_file_limit(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/'big';p.write_bytes(b'x'*10)
            with self.assertRaises(ValueError):evaluate.bounded_bytes(p,9)
    def test_generated_cases_have_no_fabricated_baseline(self):
        with tempfile.TemporaryDirectory() as d:
            manifest=generate_fixtures.generate(Path(d))
            self.assertEqual({c['id'] for c in manifest['cases']},{'mixed_cjk','image_crop','table_layout','animation_first_frame'})
            for case in manifest['cases']:
                self.assertIsNone(case['reference']);self.assertEqual(case['reference_status'],'not_captured')
                self.assertEqual(hashlib.sha256((Path(d)/case['source']).read_bytes()).hexdigest(),case['source_sha256'])
            with zipfile.ZipFile(Path(d)/'animation_first_frame.pptx') as z:
                xml=z.read('ppt/slides/slide1.xml')
                self.assertIn(b'<p:timing>',xml);self.assertIn(b'presetClass="entr"',xml)
            with zipfile.ZipFile(Path(d)/'image_crop.pptx') as z:
                self.assertIn(b'<a:srcRect',z.read('ppt/slides/slide1.xml'))


class IncompleteEvidenceTests(unittest.TestCase):
    def fixture_tree(self,root):
        import shutil
        shutil.copytree(HERE/'fixtures',root/'fixtures')
        shutil.copytree(HERE/'references',root/'references')
        return json.loads((HERE/'manifest.json').read_text(encoding='utf-8'))
    def test_no_reference_is_incomplete(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);manifest=self.fixture_tree(root);case=manifest['cases'][0];case['reference']=None
            (root/'manifest.json').write_text(json.dumps(manifest))
            result=evaluate.evaluate(root/'manifest.json',case['id'],root/'references/inherited_layout.libreoffice.pdf',case['source_sha256'])
            self.assertEqual(result['status'],'incomplete');self.assertTrue(result['pending'])
    def test_static_pdf_is_not_animation_first_frame_proof(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);manifest=self.fixture_tree(root);case=manifest['cases'][0];case['animation_first_frame']=True
            (root/'manifest.json').write_text(json.dumps(manifest))
            result=evaluate.evaluate(root/'manifest.json',case['id'],root/'references/inherited_layout.libreoffice.pdf',case['source_sha256'])
            self.assertEqual(result['status'],'incomplete')
            self.assertTrue(any('Animation' in s for s in result['pending']))
    def test_reference_tampering_is_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);manifest=self.fixture_tree(root);case=manifest['cases'][0];case['reference']['sha256']='0'*64
            (root/'manifest.json').write_text(json.dumps(manifest))
            with self.assertRaisesRegex(ValueError,'Reference hash'):
                evaluate.evaluate(root/'manifest.json',case['id'],root/'references/inherited_layout.libreoffice.pdf',case['source_sha256'])
    def test_png_visual_comparison_does_not_claim_text_validation(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);manifest=self.fixture_tree(root);case=manifest['cases'][0]
            _,images=evaluate.inspect_pdf((root/'references/inherited_layout.libreoffice.pdf').read_bytes())
            images[0].save(root/'candidate.png');(root/'manifest.json').write_text(json.dumps(manifest))
            result=evaluate.evaluate(root/'manifest.json',case['id'],root/'candidate.png',case['source_sha256'],'png')
            self.assertEqual(result['status'],'incomplete');self.assertEqual(result['pixel_metrics'][0]['mean_absolute_rgb_fraction'],0)



class PngTransparencyTests(unittest.TestCase):
    def observe(self,image,**save_options):
        import io
        data=io.BytesIO();image.save(data,format='PNG',**save_options)
        observation,images=evaluate.inspect_png(data.getvalue())
        self.assertEqual(observation['observer']['alpha_composite_background'],'white')
        return images[0]
    def test_palette_trns_transparent_index(self):
        source=Image.new('P',(2,1));source.putpalette([0,0,0,255,0,0]+[0]*762)
        source.putdata([0,1]);actual=self.observe(source,transparency=0)
        self.assertEqual([actual.getpixel((x,0)) for x in range(actual.width)],[(255,255,255),(255,0,0)])
    def test_palette_trns_alpha_table(self):
        source=Image.new('P',(2,1));source.putpalette([0,0,0,0,0,0]+[0]*762)
        source.putdata([0,1]);actual=self.observe(source,transparency=bytes([0,128]))
        self.assertEqual([actual.getpixel((x,0)) for x in range(actual.width)],[(255,255,255),(127,127,127)])
    def test_rgb_trns_transparent_color(self):
        source=Image.new('RGB',(2,1));source.putdata([(0,0,0),(255,0,0)])
        actual=self.observe(source,transparency=(0,0,0))
        self.assertEqual([actual.getpixel((x,0)) for x in range(actual.width)],[(255,255,255),(255,0,0)])
    def test_grayscale_trns(self):
        source=Image.new('L',(2,1));source.putdata([0,64])
        actual=self.observe(source,transparency=0)
        self.assertEqual([actual.getpixel((x,0)) for x in range(actual.width)],[(255,255,255),(64,64,64)])
    def test_rgba_partial_alpha_composites_once(self):
        source=Image.new('RGBA',(2,1));source.putdata([(0,0,0,128),(0,0,0,0)])
        actual=self.observe(source)
        self.assertEqual([actual.getpixel((x,0)) for x in range(actual.width)],[(127,127,127),(255,255,255)])
    def test_transparent_black_matches_white_reference_metric(self):
        source=Image.new('RGB',(10,10),(0,0,0));actual=self.observe(source,transparency=(0,0,0))
        metric=evaluate.pixel_difference(actual,Image.new('RGB',(10,10),'white'))
        self.assertEqual(metric['mean_absolute_rgb_fraction'],0)
        self.assertEqual(metric['changed_pixel_fraction'],0)



class ObservationBudgetTests(unittest.TestCase):
    # Lower the actual observer budgets against the existing tiny trusted
    # one-page baseline. No oversized/malicious document or resource exhaustion
    # is generated, and these are boundary checks, not containment tests.
    def setUp(self):
        self.data=(HERE/'references/inherited_layout.libreoffice.pdf').read_bytes()
    def test_page_count_exact_limit_and_one_over(self):
        from unittest.mock import patch
        with patch.object(evaluate,'MAX_PAGES',1):
            observation,_=evaluate.inspect_pdf(self.data)
            self.assertEqual(len(observation['pages']),1)
        with patch.object(evaluate,'MAX_PAGES',0):
            with self.assertRaisesRegex(ValueError,'Page count'):
                evaluate.inspect_pdf(self.data)
    def test_page_pixels_exact_limit_and_one_over(self):
        from unittest.mock import patch
        pixels=960*720  # 720x540 pt at the fixed 96 DPI.
        with patch.object(evaluate,'MAX_PIXELS',pixels):
            _,images=evaluate.inspect_pdf(self.data)
            self.assertEqual(images[0].size,(960,720))
        with patch.object(evaluate,'MAX_PIXELS',pixels-1):
            with self.assertRaisesRegex(ValueError,'pixel budget'):
                evaluate.inspect_pdf(self.data)
    def test_total_pixels_exact_limit_and_one_over(self):
        from unittest.mock import patch
        import fitz
        # Reuse the small real decoded page twice via an observer document
        # wrapper to distinguish aggregate accounting from per-page accounting.
        # This does not claim a malicious parser or actual two-page PDF test.
        doc=fitz.open(stream=self.data,filetype='pdf')
        class TwoPages:
            is_encrypted=False
            metadata={}
            def __len__(self):return 2
            def __iter__(self):return iter([doc[0],doc[0]])
            def __enter__(self):return self
            def __exit__(self,*args):pass
        total=2*960*720
        try:
            with patch('fitz.open',return_value=TwoPages()),patch.object(evaluate,'MAX_TOTAL_PIXELS',total):
                _,images=evaluate.inspect_pdf(self.data)
                self.assertEqual(len(images),2)
            with patch('fitz.open',return_value=TwoPages()),patch.object(evaluate,'MAX_TOTAL_PIXELS',total-1):
                with self.assertRaisesRegex(ValueError,'pixel budget'):
                    evaluate.inspect_pdf(self.data)
        finally:doc.close()
    def test_text_utf8_bytes_exact_limit_and_one_over(self):
        from unittest.mock import patch
        observation,_=evaluate.inspect_pdf(self.data)
        text=observation['pages'][0]['text'];size=len(text.encode('utf-8'))
        self.assertGreater(size,len(text),'Fixture must exercise multibyte Chinese')
        with patch.object(evaluate,'MAX_TEXT_BYTES',size):
            actual,_=evaluate.inspect_pdf(self.data)
            self.assertEqual(actual['pages'][0]['text'],text)
        with patch.object(evaluate,'MAX_TEXT_BYTES',size-1):
            with self.assertRaisesRegex(ValueError,'text exceeds'):
                evaluate.inspect_pdf(self.data)
    def test_evaluation_does_not_turn_budget_error_into_success(self):
        from unittest.mock import patch
        case=json.loads((HERE/'manifest.json').read_text(encoding='utf-8'))['cases'][0]
        for name,value in [('MAX_PAGES',0),('MAX_TOTAL_PIXELS',1),('MAX_TEXT_BYTES',1)]:
            with self.subTest(budget=name),patch.object(evaluate,name,value):
                with self.assertRaises(ValueError):
                    evaluate.evaluate(HERE/'manifest.json',case['id'],HERE/'references/inherited_layout.libreoffice.pdf',case['source_sha256'])

if __name__=='__main__':unittest.main()
