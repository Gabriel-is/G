library(dplyr)
library(readr)
library(lubridate)
d <- read_csv("tests/data/fuzz/seed53_0000.csv", show_col_types = FALSE)
result <- d |>
  group_by(g1) |> summarise(across(c(n1), ~ sum(.x)), .groups = "drop") |>
  arrange(desc(g1), n1) |>
  filter(g1 == "x" & n1 >= 1)
