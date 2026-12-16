library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
keep <- c("Biscoe", "Dream")
result <- birds |>
  filter(island %in% keep) |>
  mutate(label = paste(species, island, sep = "-"), code = toupper(tolower(species))) |>
  distinct(label, code) |>
  arrange(label)
