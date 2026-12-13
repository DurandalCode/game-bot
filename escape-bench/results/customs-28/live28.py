"""Контроль версии по журналу и сводка завершённых тренировок без публикации сырья."""
from pathlib import Path
import sys
HERE = Path(__file__).resolve().parent
sys.path.insert(0,str(HERE.parent/"customs-27"))
import standings
standings.HERE = HERE

if __name__ == "__main__":
    standings.main(int(sys.argv[1]))
