library(dplyr)
library(readr)
library(tidyr)
scores <- read_csv("tests/data/scores.csv", show_col_types = FALSE)
result <- scores |>
  pivot_longer(c(math, art), names_to = "subject", values_to = "score")
