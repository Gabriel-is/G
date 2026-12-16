library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
result <- birds |>
  summarise(
    rows = n(),
    species = n_distinct(species),
    total_mass = sum(mass_g, na.rm = TRUE),
    med_bill = median(bill_mm, na.rm = TRUE),
    var_bill = var(bill_mm, na.rm = TRUE)
  )
