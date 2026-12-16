library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
z <- function(x) (x - mean(x, na.rm = TRUE)) / sd(x, na.rm = TRUE)
result <- birds |>
  mutate(z_mass = z(mass_g)) |>
  select(id, z_mass) |>
  head(20)
