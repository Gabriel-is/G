library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
scaled <- birds |>
  mutate(across(c(bill_mm, mass_g), \(x) round(x / max(x, na.rm = TRUE), 3)))
result <- scaled |>
  group_by(species) |>
  summarise(
    across(c(bill_mm, mass_g), list(mean = \(x) mean(x, na.rm = TRUE), max = ~ max(.x, na.rm = TRUE))),
    across(where(is.character), n_distinct),
    across(starts_with("ye"), mean, .names = "avg_{.col}"),
    .groups = "drop"
  )
