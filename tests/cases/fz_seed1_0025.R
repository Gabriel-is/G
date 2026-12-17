library(dplyr)
library(readr)
d <- read_csv("tests/data/fuzz/seed1_0025.csv", show_col_types = FALSE)
result <- d |>
  group_by(g2) |> mutate(v1 = n1 - mean(n2, na.rm = TRUE)) |> ungroup() |>
  group_by(g2) |> mutate(v2 = v1 - mean(n1, na.rm = TRUE)) |> ungroup() |>
  group_by(g2) |> filter(n2 >= median(n2, na.rm = TRUE)) |> ungroup() |>
  group_by(g1) |> mutate(v3 = n3 - mean(v2, na.rm = TRUE)) |> ungroup()
