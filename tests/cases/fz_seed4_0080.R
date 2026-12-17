library(dplyr)
library(readr)
d <- read_csv("tests/data/fuzz/seed4_0080.csv", show_col_types = FALSE)
result <- d |>
  group_by(g1) |> mutate(v1 = n2 - mean(n3, na.rm = TRUE)) |> ungroup() |>
  group_by(g1) |> mutate(v2 = v1 - mean(v1, na.rm = TRUE)) |> ungroup() |>
  group_by(g1) |> filter(v1 >= median(v1, na.rm = TRUE)) |> ungroup()
