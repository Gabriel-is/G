library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
result <- birds |>
  group_by(species, island) |>
  summarise(
    n = n(),
    mean_mass = mean(mass_g, na.rm = TRUE),
    mean_bill_raw = mean(bill_mm),
    max_bill = max(bill_mm, na.rm = TRUE),
    sd_mass = sd(mass_g, na.rm = TRUE),
    .groups = "drop"
  )
