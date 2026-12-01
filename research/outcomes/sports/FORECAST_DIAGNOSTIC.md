# Three-game NBA midpoint forecast diagnostic

The frozen Rust diagnostic compared three forecasts of the same 30-second future observable midpoint on mainnet Hyperliquid. Each 120-second capture supplied 24 scheduled five-second decision ticks, of which 6 were censored at the horizon boundary, 3 lacked a fresh decision book, and 3 lacked a fresh target. Twelve paired scores per game remained. There are six disjoint 30-second forecast pairs across the entire sample and three sports fixtures. The 36 overlapping observations cannot be treated as independent replications.

| Official outcome ID | Scored pairs | Changed target midpoint | Midpoint MAE | Half blend MAE | Microprice MAE |
| --- | ---: | ---: | ---: | ---: | ---: |
| 52516 | 12 | 2 | 0.042 | 0.050 | 0.058 |
| 52569 | 12 | 12 | 1.096 | 2.195 | 5.109 |
| 52585 | 12 | 12 | 0.588 | 6.342 | 12.655 |
| Equal-game mean | | | 0.575 | 2.863 | 5.941 |

MAE is expressed in basis points of the full one-unit payout. One basis point is 0.0001 units per share. Both depth-adjusted forecasts had higher mean squared error than the unadjusted current midpoint in each game, including on the disjoint-grid sensitivity. Across games the root of the mean game MSE was 1.091, 4.665 and 9.568 full-payout basis points for midpoint, half blend and microprice respectively. Absolute effect sizes varied widely by game.

These observations support reporting the price-only reference alongside the frozen sports quoting candidate. They provide no evidence of improved 30-second midpoint forecasts from the depth tilt in this capture. The target is a displayed midpoint, missed trades remain unobserved, and this experiment does not score realized settlement, trade execution or profitability. Treat all three fixtures as development games. [Successful statistical run and source artifacts](https://github.com/TR4-io/hyperliquidamm/actions/runs/46730029399) · [Sealed three-game tapes](https://github.com/TR4-io/hyperliquidamm/actions/runs/46729706942)
