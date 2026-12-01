import unittest

from score import MINUTE, forecast, summarize


class CalibrationFixture(unittest.TestCase):
    def test_last_completed_nonempty_minute_before_cutoff(self):
        coin = "#950"
        cutoff = 60*MINUTE
        def candle(t, p, n=1):
            return {"s":coin,"i":"1m","t":t,"T":t+MINUTE-1,"c":p,"v":n,"n":n}
        bars=[candle(cutoff-16*MINUTE,0.1),candle(cutoff-2*MINUTE,0.6),
              candle(cutoff-MINUTE,0.3,0),candle(cutoff,0.9)]
        self.assertEqual(forecast(bars,coin,cutoff)[1],0.6)
        self.assertIsNone(forecast([bars[0],bars[-1]],coin,cutoff))
        with self.assertRaises(ValueError):
            forecast(bars,"#951",cutoff)

    def test_brier_and_coverage(self):
        rows=[{"status":"scored","brier":0.04,"lastTradeClose":0.8,"yesPayoff":1},
              {"status":"scored","brier":0.16,"lastTradeClose":0.4,"yesPayoff":0},
              {"status":"no_pre_cutoff_trade_candle"}]
        s=summarize(rows)
        self.assertAlmostEqual(s["brier"],0.1)
        self.assertEqual(s["counts"]["scored"],2)
        self.assertEqual(s["constantHalfBrier"],0.25)
        self.assertIsNone(summarize([rows[-1]])["brier"])


if __name__=="__main__":
    unittest.main()
