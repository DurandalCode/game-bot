# Build by default. Use -Start only after stopping the sender on the other computer.
[CmdletBinding()]
param([switch]$Start)

$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $cargoArgs = @('--release', '--locked', '--manifest-path', 'bot/Cargo.toml', '--bin', 'game-bot-harness')
    if ($Start) {
        Get-Command curl.exe -CommandType Application -ErrorAction Stop | Out-Null
        $botArgs = @(
            'run', '--contract', 'datsescape',
            '--arena', 'https://games-test.datsteam.dev',
            '--api-file', 'examples/datsescape-contract.json',
            '--policy', 'customs21',
            '--strategy-file', 'examples/datsescape-surveyor.json',
            '--token-env', 'DATS_TEAM_TOKEN',
            '--match-id', 'datsescape-surveyor-test',
            '--data', '.game-bot/surveyor-test',
            '--no-control', '--no-analyst'
        )
        & cargo run @cargoArgs -- @botArgs
    } else {
        & cargo build @cargoArgs
    }
    if ($LASTEXITCODE -ne 0) { throw "Cargo exited with code $LASTEXITCODE" }
} finally {
    Pop-Location
}
