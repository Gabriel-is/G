library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
# groups come out in level order, not alphabetical
by_island <- birds |>
  mutate(island = factor(island, levels = c("Torgersen", "Dream", "Biscoe"))) |>
  group_by(island, sex) |>
  summarise(n = n(), m = mean(mass_g, na.rm = TRUE), .groups = "drop")
result <- by_island |> mutate(code = as.integer(island)) |> filter(island != "Dream")
