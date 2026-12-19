library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
# summaries that use earlier summaries; group_by on a computed column
result <- birds |>
  group_by(species, era = year %/% 2 * 2, heavy = mass_g > 4500) |>
  summarise(
    n = n(),
    total = sum(mass_g, na.rm = TRUE),
    avg = total / n,
    avg_kg = round(avg / 1000, 2),
    label = paste(n, "birds", sep = " "),
    share = round(n / sum(n), 3),
    .groups = "drop"
  ) |>
  arrange(species, era, heavy)
