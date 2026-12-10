$ErrorActionPreference = 'Stop'

function Fail([string] $message) {
    Write-Host $message -ForegroundColor Red
    exit 1
}

function Warn([string] $message) {
    Write-Host $message -ForegroundColor Yellow
}

$paths = @(
    'src/**',
    'editor/**',
    'build.rs',
    'Cargo.toml',
    'Cargo.lock',
    'engine-rev',
    '.github/workflows/editor.yml'
)

try {
    if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
        Fail 'Git is not installed. Install it with: winget install Git.Git'
    }
    git lfs version | Out-Null
    if ($LASTEXITCODE -ne 0) {
        Fail 'Git LFS is not installed. Install Git for Windows, which includes it, then run: git lfs install'
    }
    if (-not (Get-Command gh -ErrorAction SilentlyContinue)) {
        Fail 'The GitHub CLI is not installed. Install it with: winget install GitHub.cli'
    }
    gh auth status | Out-Null
    if ($LASTEXITCODE -ne 0) {
        Fail 'The GitHub CLI is not logged in. Run: gh auth login'
    }

    $root = Split-Path -Parent $PSScriptRoot
    Push-Location $root

    git pull --ff-only
    if ($LASTEXITCODE -ne 0) {
        Warn 'Could not update to the latest commit; going on with the current one.'
    }
    git lfs pull
    if ($LASTEXITCODE -ne 0) {
        Warn 'Could not download the LFS files; going on with what is here.'
    }

    $owner, $name = gh repo view --json owner,name --jq '.owner.login,.name'
    if ($LASTEXITCODE -ne 0 -or -not $name) {
        Fail "Could not find the GitHub repository of $root. Check that its remote is on GitHub."
    }
    $repo = "$owner/$name"
    $actions = "https://github.com/$repo/actions/workflows/editor.yml"

    $code = git rev-list -1 HEAD -- @paths
    if ($LASTEXITCODE -ne 0 -or -not $code) {
        Fail "Could not find the commit that last changed the editor in $root."
    }

    $tags = @(gh release list --limit 100 --json tagName --jq '.[].tagName')
    if ($LASTEXITCODE -ne 0) {
        Fail "Could not list the releases of $repo."
    }

    $build = $null
    foreach ($commit in @(git rev-list --ancestry-path "${code}..HEAD") + $code) {
        if ($tags -contains "editor-$commit") {
            $build = $commit
            break
        }
    }
    if (-not $build) {
        Fail "The editor for commit $($code.Substring(0, 7)) is not released: its build is pending or failed. See $actions"
    }

    $cache = Join-Path $env:LOCALAPPDATA "Concerto\$owner-$name"
    $dir = Join-Path $cache "editor-$build"
    $exe = Join-Path $dir '{{editor_package}}.exe'
    if (-not (Test-Path $exe)) {
        $download = Join-Path $cache 'download'
        if (Test-Path $download) {
            Remove-Item $download -Recurse -Force
        }
        gh release download "editor-$build" --pattern '*-windows.zip' --dir $download
        if ($LASTEXITCODE -ne 0) {
            Fail "Could not download release editor-$build of $repo."
        }
        foreach ($zip in Get-ChildItem $download -Filter '*-windows.zip') {
            Expand-Archive $zip.FullName -DestinationPath $download
            Remove-Item $zip.FullName
        }
        if (Test-Path $dir) {
            Remove-Item $dir -Recurse -Force
        }
        Move-Item $download $dir
        if (-not (Test-Path $exe)) {
            Fail "Release editor-$build of $repo holds no {{editor_package}}.exe."
        }
    }
    (Get-Item $dir).LastWriteTime = Get-Date
    Get-ChildItem $cache -Directory -Filter 'editor-*' |
        Sort-Object LastWriteTime -Descending |
        Select-Object -Skip 3 |
        Remove-Item -Recurse -Force -ErrorAction SilentlyContinue

    & $exe --project $root @args
} catch {
    Write-Host $_ -ForegroundColor Red
    exit 1
} finally {
    Pop-Location -ErrorAction SilentlyContinue
    Read-Host 'Press Enter to close'
}
