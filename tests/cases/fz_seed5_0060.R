library(dplyr)
library(readr)
d <- read_csv("tests/data/fuzz/seed5_0060.csv", show_col_types = FALSE)
result <- d |>
  mutate(v1 = case_when(n1 > 1 ~ 1, n1 < -1 ~ -1, .default = 0)) |>
  group_by(g2) |> mutate(v2 = n2 - mean(v1, na.rm = TRUE)) |> ungroup() |>
  group_by(g1) |> mutate(v3 = n3 - mean(n2, na.rm = TRUE)) |> ungroup() |>
  arrange(desc(v3), desc(n2))
