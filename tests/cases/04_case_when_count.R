library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
result <- birds |>
  mutate(size = case_when(
    mass_g < 3500 ~ "small",
    mass_g < 5000 ~ "medium",
    TRUE ~ "large"
  )) |>
  count(species, size)
