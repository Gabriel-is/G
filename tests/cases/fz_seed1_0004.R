library(dplyr)
library(readr)
d <- read_csv("tests/data/fuzz/seed1_0004.csv", show_col_types = FALSE)
result <- d |>
  select(g1, n2, g2, n3, n1) |>
  group_by(g1, g2) |> summarise(v1 = max(n2, na.rm = TRUE), v2 = mean(n2), v3 = median(n3, na.rm = TRUE), .groups = "drop")
