import unittest
from datetime import datetime,timezone
from discover import inventory

NOW=datetime(2026,12,1,18,tzinfo=timezone.utc)
F="competition:NBA|contestType:Match|countedPlay:the full game including overtime|officialSource:nba.com|participantA:ATL full|participantB:PHI full|resolutionDeadline:20270305-0000|scheduledStart:20261205-0000|shortNameA:ATL|shortNameB:PHI|sport:Basketball|stage:Regular Season"
def market(oid,form=F):
    return {"outcome":oid,"name":"template:sportsContestWinner","description":form,"venue":"out","quoteToken":"USDC",
            "sideSpecs":[{"name":"template:{shortNameA}"},{"name":"template:{shortNameB}"}]}

class SelectionTests(unittest.TestCase):
    def test_resolves_direction_and_selects_earliest(self):
        m={"outcomes":[market(44),market(100,F.replace("20261205-0000","20261203-0000"))],"questions":[]}
        x=inventory(m,[{"id":"sportsContestWinner","role":{"standaloneOutcome":{"sideNames":["{shortNameA}","{shortNameB}"]}},"description":"If canceled, split equally."}],NOW)
        self.assertEqual(x["selectedOutcome"],100)
        self.assertEqual(x["selected"]["sides"][0]["team"],"ATL full")
        self.assertEqual(x["selected"]["sides"][1]["coin"],"#1001")
        self.assertTrue(x["templateRules"]["textMatches"]["fractional"])
        with self.assertRaises(ValueError):
            inventory(m,[{"id":"sportsContestWinner","role":{"question":{}}}],NOW)
    def test_ambiguous_events_and_sources_are_excluded(self):
        rows=[market(1),market(2),market(3,F.replace("nba.com","nba.com.example")),market(4),
              market(5,F.replace("20261205-0000","20261201-1810"))]
        rows[3]["sideSpecs"].reverse()
        x=inventory({"outcomes":rows},None,NOW)
        self.assertEqual(x["selectedOutcome"],None)
        self.assertEqual(x["rejections"]["duplicate_event_identifiers"],2)
        self.assertEqual(x["rejections"]["unverified_side_mapping"],1)
        self.assertEqual(x["rejections"]["unverified_resolution_source"],1)
        self.assertEqual(x["rejections"]["insufficient_pregame_time"],1)
        self.assertEqual(x["templateRules"]["status"],"terms_missing")
    def test_question_children_and_duplicate_ids(self):
        self.assertIsNone(inventory({"outcomes":[market(4)],"questions":[{"namedOutcomes":[4],"fallbackOutcome":3}]},None,NOW)["selected"])
        with self.assertRaises(ValueError):
            inventory({"outcomes":[market(1),market(1)]},None,NOW)

if __name__=="__main__":
    unittest.main()
