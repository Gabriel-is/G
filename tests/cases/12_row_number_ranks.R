library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
result <- birds |>
  filter(id <= 120) |>
  mutate(rn = row_number()) |>
  group_by(species) |>
  mutate(
    rn_g = row_number(),
    by_mass = row_number(mass_g),
    by_mass_desc = row_number(desc(mass_g)),
    mr = min_rank(year),
    dr = dense_rank(desc(year))
  ) |>
  ungroup() |>
  filter(row_number() <= 100)
