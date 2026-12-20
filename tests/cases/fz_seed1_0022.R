library(dplyr)
library(readr)
library(lubridate)
d <- read_csv("tests/data/fuzz/seed1_0022.csv", show_col_types = FALSE)
result <- d |>
  group_by(g1) |> mutate(v1 = n1 - mean(n2, na.rm = TRUE)) |> ungroup() |>
  group_by(g2) |> summarise(v2 = min(v1), .groups = "drop")
