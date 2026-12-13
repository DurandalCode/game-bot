"""Аудит раундов 2.5 и 2.6 с учётом журнала ротации."""
from pathlib import Path
import sys
HERE = Path(__file__).resolve().parent
sys.path.insert(0,str(HERE.parent/'customs-26'))
import rounds
rounds.HERE = HERE
rounds.ROUNDS = {52: ('18561-68a7eb','customs25'),53: ('18562-d36d9e','customs26')}

if __name__=='__main__':
    journal = HERE.parents[2]/'.game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl'
    reports = [rounds.audit_round(n,journal) for n in rounds.ROUNDS]
    rounds.save('timing.csv',[r for rows,_,_ in reports for r in rows])
    rounds.save('opportunities.csv',[r for _,r,_ in reports])
    rounds.save('heading.csv',[r for _,_,r in reports])
