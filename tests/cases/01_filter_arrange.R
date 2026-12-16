library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
result <- birds |>
  filter(species == "Gentoo", mass_g > 4000) |>
  arrange(desc(mass_g), id)
