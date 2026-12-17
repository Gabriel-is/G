library(dplyr)
library(readr)
library(tidyr)
scores <- read_csv("tests/data/scores.csv", show_col_types = FALSE)
long <- scores |>
  pivot_longer(c(math, art), names_to = "subject", values_to = "score")
result <- long |>
  pivot_wider(names_from = subject, values_from = score, values_fill = 0)
