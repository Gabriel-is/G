library(dplyr)
library(readr)
d <- read_csv("tests/data/fuzz/seed3_0037.csv", show_col_types = FALSE)
result <- d |>
  group_by(g2) |> mutate(v1 = n3 - mean(n1, na.rm = TRUE)) |> ungroup() |>
  filter(is.na(v1) | v1 < 0)
