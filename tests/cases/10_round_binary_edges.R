library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
# halves and binary near-misses: R 4.x rounds by the exact stored value
result <- birds |>
  filter(!is.na(bill_mm)) |>
  mutate(
    r0 = round(bill_mm / 2),
    r1 = round(bill_mm / 8, 1),
    r2 = round(id / 8 + 0.005, 2),
    r3 = round(mass_g / 1000, 3)
  ) |>
  select(id, r0, r1, r2, r3)
