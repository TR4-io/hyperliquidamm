import unittest
from decimal import Decimal as D
from opportunities import study

class OpportunityTests(unittest.TestCase):
    def test_strict_size_age_and_empty_time(self):
        books=[(t,t,D(".4"),D(".6")) for t in range(0,23000,1000)]
        trades=[(500,501,"A",D(".39"),D(99)),(600,601,"A",D(".4"),D(99)),
                (650,651,"A",D(".39"),D(49)),(3000,3100,"A",D(".39"),D(50))]
        x=study(0,22000,books,trades,500,1,D(0))
        self.assertEqual(x["bid"]["proxyAgeMs"],[2500])
        self.assertEqual(x["bid"]["atRisk"],[2,2,1])
        self.assertEqual(x["ask"]["counts"]["noObservedThrough"],2)
        self.assertEqual(x["ask"]["counts"]["rightCensored"],1)
    def test_post_only_and_late_print(self):
        books=[(0,0,D(".4"),D(".6")),(300,300,D(".38"),D(".4")),(9000,9000,D(".4"),D(".6"))]
        x=study(0,12000,books,[(1100,10200,"B",D(".61"),D(50))],500,1,D(0))
        self.assertEqual(x["bid"]["counts"]["crossAtActivation"],1)
        self.assertEqual(x["ask"]["counts"]["printTimingCensored"],1)

if __name__=="__main__":unittest.main()
