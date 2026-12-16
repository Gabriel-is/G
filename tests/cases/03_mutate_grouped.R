library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
result <- birds %>%
  group_by(species) %>%
  mutate(
    mass_kg = mass_g / 1000,
    rel = mass_g - mean(mass_g, na.rm = TRUE),
    heavy = if_else(mass_g > 4500, "heavy", "light")
  ) %>%
  ungroup() %>%
  select(id, species, mass_kg, rel, heavy) %>%
  arrange(id)
