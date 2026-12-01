import unittest

from btc_reference import HOUR, probability


class ReferenceTest(unittest.TestCase):
    def test_requires_contiguous_completed_hours_and_excludes_future(self):
        cutoff=99*HOUR
        def bar(t,p):
            return {"t":t,"T":t+HOUR-1,"s":"BTC","i":"1h","c":p,"n":1,"v":"1"}
        bars=[bar(t,250+((t//HOUR)%5)) for t in range(cutoff-49*HOUR,cutoff,HOUR)]
        full=probability(bars,cutoff,250)
        self.assertEqual(full["status"],"scored")
        self.assertTrue(0<full["pYes"]<1)
        self.assertEqual(full["returnCount"],48)
        self.assertEqual(full["lastCandleEndMs"],cutoff-1)
        self.assertEqual(full,probability(bars+[bar(cutoff,2000)],cutoff,250))
        self.assertEqual(probability(bars[1:],cutoff,250)["status"],"incomplete_hourly_history")
        with self.assertRaises(ValueError):
            probability(bars+[bar(cutoff-HOUR,2000)],cutoff,250)


if __name__=="__main__":
    unittest.main()
