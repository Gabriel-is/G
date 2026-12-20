library(dplyr)
library(readr)
library(lubridate)
d <- read_csv("tests/data/fuzz/seed52_0025.csv", show_col_types = FALSE)
result <- d |>
  filter(g1 == "x" & n3 >= 1) |>
  group_by(g2) |> summarise(v1 = min(dt, na.rm = TRUE), v2 = max(dt, na.rm = TRUE), .groups = "drop") |>
  arrange(desc(v1), g2) |>
  distinct(g2)
