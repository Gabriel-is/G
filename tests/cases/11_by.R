library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
# .by: per-operation grouping; summarise(.by) keeps first-appearance order
result <- birds |>
  filter(bill_mm > mean(bill_mm, na.rm = TRUE), .by = species) |>
  mutate(rel = mass_g - mean(mass_g, na.rm = TRUE), .by = c(species, sex)) |>
  summarise(n = n(), m = mean(rel, na.rm = TRUE), top = max(bill_mm), .by = c(island, species))
