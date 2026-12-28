[CmdletBinding()]
param(
    [string]$Version = "",
    [string]$ExePath = "",
    [string]$IconPath = "",
    [string]$OutputPath = "",
    [string]$RepoUrl = ""
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot

if ([string]::IsNullOrWhiteSpace($Version)) {
    $cargoToml = Join-Path $repoRoot "Cargo.toml"
    if (Test-Path -LiteralPath $cargoToml) {
        $match = Select-String -LiteralPath $cargoToml -Pattern '^\s*version\s*=\s*"([^"]+)"' | Select-Object -First 1
        if ($match) {
            $Version = $match.Matches[0].Groups[1].Value.Trim()
        }
    }
    if ([string]::IsNullOrWhiteSpace($Version)) {
        $Version = "0.1.0"
    }
}

$Version = $Version.Trim() -replace '^[vV]', ''
if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    throw "Versión inválida '$Version'. Usa formato semántico X.Y.Z (por ejemplo 0.1.0)."
}

if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $ExePath = Join-Path $repoRoot "target\release\MediaPeek.exe"
}

if ([string]::IsNullOrWhiteSpace($IconPath)) {
    $directIco = Join-Path $repoRoot "target\release\MediaPeek.ico"
    if (Test-Path -LiteralPath $directIco) {
        $IconPath = $directIco
    } else {
        $buildDir = Join-Path $repoRoot "target\release\build"
        if (Test-Path -LiteralPath $buildDir) {
            $foundIco = Get-ChildItem -LiteralPath $buildDir -Recurse -Filter "MediaPeek.ico" -ErrorAction SilentlyContinue |
                Sort-Object LastWriteTimeUtc -Descending |
                Select-Object -First 1
            if ($foundIco) {
                $IconPath = $foundIco.FullName
            }
        }
    }
}

if ([string]::IsNullOrWhiteSpace($OutputPath)) {
    $OutputPath = Join-Path $repoRoot ("dist\MediaPeek-" + $Version + "-x64.msi")
}

if (-not (Test-Path -LiteralPath $ExePath)) {
    throw "No se encontró el ejecutable compilado en: $ExePath. Ejecuta 'cargo build --release' primero."
}
if ([string]::IsNullOrWhiteSpace($IconPath) -or -not (Test-Path -LiteralPath $IconPath)) {
    throw "No se encontró MediaPeek.ico. Ejecuta 'cargo build --release' o indica -IconPath."
}

$ExePath = (Resolve-Path -LiteralPath $ExePath).Path
$IconPath = (Resolve-Path -LiteralPath $IconPath).Path
$OutputPath = [System.IO.Path]::GetFullPath($OutputPath)
$outDir = Split-Path -Parent $OutputPath
if (-not (Test-Path -LiteralPath $outDir)) {
    New-Item -ItemType Directory -Path $outDir -Force | Out-Null
}

# Fixed UpgradeCode across all MediaPeek versions; deterministic ProductCode per Version; fresh PackageCode per build
$upgradeCode = "{7B4A9C12-3E8F-4D6A-B521-9F0E6C8A2D41}"

function New-DeterministicGuid([string]$seed) {
    $md5 = [System.Security.Cryptography.MD5]::Create()
    try {
        $bytes = $md5.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($seed))
        $bytes[6] = ($bytes[6] -band 0x0F) -bor 0x30
        $bytes[8] = ($bytes[8] -band 0x3F) -bor 0x80
        return ("{" + ([Guid]::new($bytes)).ToString().ToUpperInvariant() + "}")
    } finally {
        $md5.Dispose()
    }
}

$productCode = New-DeterministicGuid ("MediaPeek-x64-MSI-ProductCode-" + $Version)
$packageCode = "{" + [Guid]::NewGuid().ToString().ToUpperInvariant() + "}"

# Inline C# P/Invoke wrapper over native Windows msi.dll (zero external tools required)
$msiInteropCode = @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

namespace MediaPeekMsi
{
    public sealed class MsiDb : IDisposable
    {
        private IntPtr _hDb = IntPtr.Zero;

        private const int MSIDBOPEN_CREATE = 3;
        private const int VT_I2 = 2;
        private const int VT_I4 = 3;
        private const int VT_LPSTR = 30;
        private const int VT_FILETIME = 64;

        [StructLayout(LayoutKind.Sequential)]
        private struct FILETIME
        {
            public uint dwLowDateTime;
            public uint dwHighDateTime;
        }

        [DllImport("msi.dll", CharSet = CharSet.Unicode)]
        private static extern uint MsiOpenDatabaseW(string szDatabasePath, IntPtr szPersist, out IntPtr phDatabase);

        [DllImport("msi.dll", CharSet = CharSet.Unicode)]
        private static extern uint MsiDatabaseImportW(IntPtr hDatabase, string szFolderPath, string szFileName);

        [DllImport("msi.dll", CharSet = CharSet.Unicode)]
        private static extern uint MsiDatabaseOpenViewW(IntPtr hDatabase, string szQuery, out IntPtr phView);

        [DllImport("msi.dll")]
        private static extern uint MsiViewExecute(IntPtr hView, IntPtr hRecord);

        [DllImport("msi.dll")]
        private static extern uint MsiViewClose(IntPtr hView);

        [DllImport("msi.dll")]
        private static extern IntPtr MsiCreateRecord(uint cParams);

        [DllImport("msi.dll", CharSet = CharSet.Unicode)]
        private static extern uint MsiRecordSetStringW(IntPtr hRecord, uint iField, string szValue);

        [DllImport("msi.dll")]
        private static extern uint MsiRecordSetInteger(IntPtr hRecord, uint iField, int iValue);

        [DllImport("msi.dll", CharSet = CharSet.Unicode)]
        private static extern uint MsiRecordSetStreamW(IntPtr hRecord, uint iField, string szFilePath);

        [DllImport("msi.dll")]
        private static extern uint MsiDatabaseCommit(IntPtr hDatabase);

        [DllImport("msi.dll")]
        private static extern uint MsiCloseHandle(IntPtr hAny);

        [DllImport("msi.dll", CharSet = CharSet.Unicode)]
        private static extern uint MsiGetSummaryInformationW(IntPtr hDatabase, string szDatabasePath, uint uiUpdateCount, out IntPtr phSummaryInfo);

        [DllImport("msi.dll", CharSet = CharSet.Unicode)]
        private static extern uint MsiSummaryInfoSetPropertyW(IntPtr hSummaryInfo, uint uiProperty, uint uiDataType, int iValue, ref FILETIME pftValue, string szValue);

        [DllImport("msi.dll")]
        private static extern uint MsiSummaryInfoPersist(IntPtr hSummaryInfo);

        [DllImport("msi.dll", CharSet = CharSet.Unicode)]
        private static extern uint MsiGetFileVersionW(string szFilePath, StringBuilder lpVersionBuf, ref uint pcchVersionBuf, StringBuilder lpLangBuf, ref uint pcchLangBuf);

        private static void Check(uint err, string context)
        {
            if (err != 0)
            {
                throw new InvalidOperationException(string.Format("MSI error {0} en: {1}", err, context));
            }
        }

        public static void GetFileVersionInfo(string filePath, out string version, out string language)
        {
            uint vLen = 128;
            uint lLen = 128;
            var vBuf = new StringBuilder((int)vLen);
            var lBuf = new StringBuilder((int)lLen);
            uint rc = MsiGetFileVersionW(filePath, vBuf, ref vLen, lBuf, ref lLen);
            if (rc == 0)
            {
                version = vBuf.ToString();
                language = lBuf.ToString();
            }
            else
            {
                version = "";
                language = "";
            }
        }

        public MsiDb(string msiPath)
        {
            if (File.Exists(msiPath))
            {
                File.Delete(msiPath);
            }
            Check(MsiOpenDatabaseW(msiPath, new IntPtr(MSIDBOPEN_CREATE), out _hDb), "MsiOpenDatabaseW");
        }

        public void SetCodepage1252(string tempDir)
        {
            string idtPath = Path.Combine(tempDir, "_ForceCodepage.idt");
            File.WriteAllText(idtPath, "\r\n\r\n1252\t_ForceCodepage\r\n", Encoding.ASCII);
            Check(MsiDatabaseImportW(_hDb, tempDir, "_ForceCodepage.idt"), "MsiDatabaseImportW(_ForceCodepage)");
        }

        public void ImportIdt(string folder, string fileName)
        {
            Check(MsiDatabaseImportW(_hDb, folder, fileName), "MsiDatabaseImportW(" + fileName + ")");
        }

        public void Exec(string sql)
        {
            IntPtr hView = IntPtr.Zero;
            try
            {
                Check(MsiDatabaseOpenViewW(_hDb, sql, out hView), "OpenView: " + sql);
                Check(MsiViewExecute(hView, IntPtr.Zero), "Execute: " + sql);
            }
            finally
            {
                if (hView != IntPtr.Zero)
                {
                    MsiViewClose(hView);
                    MsiCloseHandle(hView);
                }
            }
        }

        public void Insert(string table, string[] columns, object[] values)
        {
            if (columns.Length != values.Length)
            {
                throw new ArgumentException("Columns y values deben tener la misma longitud.");
            }

            var sb = new StringBuilder();
            sb.Append("INSERT INTO `").Append(table).Append("` (");
            for (int i = 0; i < columns.Length; i++)
            {
                if (i > 0) sb.Append(", ");
                sb.Append('`').Append(columns[i]).Append('`');
            }
            sb.Append(") VALUES (");
            for (int i = 0; i < values.Length; i++)
            {
                if (i > 0) sb.Append(", ");
                sb.Append('?');
            }
            sb.Append(')');

            IntPtr hRec = MsiCreateRecord((uint)values.Length);
            IntPtr hView = IntPtr.Zero;
            try
            {
                for (int i = 0; i < values.Length; i++)
                {
                    object val = values[i];
                    uint field = (uint)(i + 1);
                    if (val == null || val == DBNull.Value)
                    {
                        // Leave null
                    }
                    else if (val is int)
                    {
                        Check(MsiRecordSetInteger(hRec, field, (int)val), "SetInteger " + table + "." + columns[i]);
                    }
                    else if (val is long)
                    {
                        Check(MsiRecordSetInteger(hRec, field, checked((int)(long)val)), "SetInteger " + table + "." + columns[i]);
                    }
                    else
                    {
                        Check(MsiRecordSetStringW(hRec, field, val.ToString()), "SetString " + table + "." + columns[i]);
                    }
                }

                string sql = sb.ToString();
                Check(MsiDatabaseOpenViewW(_hDb, sql, out hView), "OpenView: " + sql);
                Check(MsiViewExecute(hView, hRec), "Execute insert into " + table);
            }
            finally
            {
                if (hView != IntPtr.Zero)
                {
                    MsiViewClose(hView);
                    MsiCloseHandle(hView);
                }
                if (hRec != IntPtr.Zero)
                {
                    MsiCloseHandle(hRec);
                }
            }
        }

        public void InsertStream(string table, string keyCol, string dataCol, string keyValue, string filePath)
        {
            IntPtr hRec = MsiCreateRecord(2);
            IntPtr hView = IntPtr.Zero;
            try
            {
                Check(MsiRecordSetStringW(hRec, 1, keyValue), "SetString stream key");
                Check(MsiRecordSetStreamW(hRec, 2, filePath), "SetStream " + filePath);
                string sql = string.Format("INSERT INTO `{0}` (`{1}`, `{2}`) VALUES (?, ?)", table, keyCol, dataCol);
                Check(MsiDatabaseOpenViewW(_hDb, sql, out hView), "OpenView stream: " + sql);
                Check(MsiViewExecute(hView, hRec), "Execute stream insert into " + table);
            }
            finally
            {
                if (hView != IntPtr.Zero)
                {
                    MsiViewClose(hView);
                    MsiCloseHandle(hView);
                }
                if (hRec != IntPtr.Zero)
                {
                    MsiCloseHandle(hRec);
                }
            }
        }

        public void SetSummaryInformation(
            string title,
            string subject,
            string author,
            string keywords,
            string comments,
            string template,
            string packageCode,
            int pageCount,
            int wordCount,
            string appName)
        {
            IntPtr hSum = IntPtr.Zero;
            try
            {
                Check(MsiGetSummaryInformationW(_hDb, null, 20, out hSum), "MsiGetSummaryInformationW");
                FILETIME zeroFt = new FILETIME();
                long ftLong = DateTime.UtcNow.ToFileTimeUtc();
                FILETIME nowFt = new FILETIME
                {
                    dwLowDateTime = (uint)(ftLong & 0xFFFFFFFF),
                    dwHighDateTime = (uint)((ftLong >> 32) & 0xFFFFFFFF)
                };

                Check(MsiSummaryInfoSetPropertyW(hSum, 1, VT_I2, 1252, ref zeroFt, null), "PID_CODEPAGE");
                Check(MsiSummaryInfoSetPropertyW(hSum, 2, VT_LPSTR, 0, ref zeroFt, title), "PID_TITLE");
                Check(MsiSummaryInfoSetPropertyW(hSum, 3, VT_LPSTR, 0, ref zeroFt, subject), "PID_SUBJECT");
                Check(MsiSummaryInfoSetPropertyW(hSum, 4, VT_LPSTR, 0, ref zeroFt, author), "PID_AUTHOR");
                Check(MsiSummaryInfoSetPropertyW(hSum, 5, VT_LPSTR, 0, ref zeroFt, keywords), "PID_KEYWORDS");
                Check(MsiSummaryInfoSetPropertyW(hSum, 6, VT_LPSTR, 0, ref zeroFt, comments), "PID_COMMENTS");
                Check(MsiSummaryInfoSetPropertyW(hSum, 7, VT_LPSTR, 0, ref zeroFt, template), "PID_TEMPLATE");
                Check(MsiSummaryInfoSetPropertyW(hSum, 9, VT_LPSTR, 0, ref zeroFt, packageCode), "PID_REVNUMBER");
                Check(MsiSummaryInfoSetPropertyW(hSum, 12, VT_FILETIME, 0, ref nowFt, null), "PID_CREATE_DTM");
                Check(MsiSummaryInfoSetPropertyW(hSum, 13, VT_FILETIME, 0, ref nowFt, null), "PID_LASTSAVE_DTM");
                Check(MsiSummaryInfoSetPropertyW(hSum, 14, VT_I4, pageCount, ref zeroFt, null), "PID_PAGECOUNT");
                Check(MsiSummaryInfoSetPropertyW(hSum, 15, VT_I4, wordCount, ref zeroFt, null), "PID_WORDCOUNT");
                Check(MsiSummaryInfoSetPropertyW(hSum, 18, VT_LPSTR, 0, ref zeroFt, appName), "PID_APPNAME");
                Check(MsiSummaryInfoSetPropertyW(hSum, 19, VT_I4, 2, ref zeroFt, null), "PID_SECURITY");

                Check(MsiSummaryInfoPersist(hSum), "MsiSummaryInfoPersist");
            }
            finally
            {
                if (hSum != IntPtr.Zero)
                {
                    MsiCloseHandle(hSum);
                }
            }
        }

        public void Commit()
        {
            Check(MsiDatabaseCommit(_hDb), "MsiDatabaseCommit");
        }

        public void Dispose()
        {
            if (_hDb != IntPtr.Zero)
            {
                MsiCloseHandle(_hDb);
                _hDb = IntPtr.Zero;
            }
        }
    }
}
'@

if (-not ("MediaPeekMsi.MsiDb" -as [type])) {
    Add-Type -TypeDefinition $msiInteropCode -Language CSharp
}

# Create temporary workspace for CAB creation and codepage IDT
$tempWork = Join-Path ([System.IO.Path]::GetTempPath()) ("MediaPeekMsiBuild_" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tempWork -Force | Out-Null

try {
    # 1. Build embedded LZX-compressed cabinet (#MediaPeek.cab) using Windows makecab.exe
    $cabName = "MediaPeek.cab"
    $cabPath = Join-Path $tempWork $cabName
    $ddfPath = Join-Path $tempWork "MediaPeek.ddf"

    $ddfLines = @(
        ".OPTION EXPLICIT",
        ".Set InfFileName=nul",
        ".Set RptFileName=nul",
        ".Set CabinetNameTemplate=$cabName",
        ".Set DiskDirectory1=$tempWork",
        ".Set CompressionType=LZX",
        ".Set CompressionMemory=21",
        ".Set Cabinet=on",
        ".Set Compress=on",
        ".Set MaxDiskSize=0",
        "`"$ExePath`" MediaPeekExe"
    )
    [System.IO.File]::WriteAllLines($ddfPath, $ddfLines, [System.Text.Encoding]::Default)

    $makeCabOut = & makecab.exe /V0 /F $ddfPath 2>&1
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $cabPath)) {
        throw "makecab.exe falló (exit $LASTEXITCODE): $($makeCabOut -join "`n")"
    }

    # Read PE version & language directly from MediaPeek.exe via MsiGetFileVersionW
    $exeVersion = ""
    $exeLang = ""
    [MediaPeekMsi.MsiDb]::GetFileVersionInfo($ExePath, [ref]$exeVersion, [ref]$exeLang)
    if ([string]::IsNullOrWhiteSpace($exeVersion)) {
        $exeVersion = "$Version.0"
    }
    $exeSize = [int](Get-Item -LiteralPath $ExePath).Length

    # 2. Create MSI database and populate all standard tables
    $db = [MediaPeekMsi.MsiDb]::new($OutputPath)
    try {
        $db.SetCodepage1252($tempWork)

        # --- Table Schemas (exact Microsoft Windows Installer column definitions) ---
        $db.Exec("CREATE TABLE ``Property`` (``Property`` CHAR(72) NOT NULL, ``Value`` LONGCHAR NOT NULL LOCALIZABLE PRIMARY KEY ``Property``)")
        $db.Exec("CREATE TABLE ``Directory`` (``Directory`` CHAR(72) NOT NULL, ``Directory_Parent`` CHAR(72), ``DefaultDir`` CHAR(255) NOT NULL LOCALIZABLE PRIMARY KEY ``Directory``)")
        $db.Exec("CREATE TABLE ``Feature`` (``Feature`` CHAR(38) NOT NULL, ``Feature_Parent`` CHAR(38), ``Title`` CHAR(64) LOCALIZABLE, ``Description`` CHAR(255) LOCALIZABLE, ``Display`` SHORT, ``Level`` SHORT NOT NULL, ``Directory_`` CHAR(72), ``Attributes`` SHORT NOT NULL PRIMARY KEY ``Feature``)")
        $db.Exec("CREATE TABLE ``Component`` (``Component`` CHAR(72) NOT NULL, ``ComponentId`` CHAR(38), ``Directory_`` CHAR(72) NOT NULL, ``Attributes`` SHORT NOT NULL, ``Condition`` CHAR(255), ``KeyPath`` CHAR(72) PRIMARY KEY ``Component``)")
        $db.Exec("CREATE TABLE ``FeatureComponents`` (``Feature_`` CHAR(38) NOT NULL, ``Component_`` CHAR(72) NOT NULL PRIMARY KEY ``Feature_``, ``Component_``)")
        $db.Exec("CREATE TABLE ``File`` (``File`` CHAR(72) NOT NULL, ``Component_`` CHAR(72) NOT NULL, ``FileName`` CHAR(255) NOT NULL LOCALIZABLE, ``FileSize`` LONG NOT NULL, ``Version`` CHAR(72), ``Language`` CHAR(20), ``Attributes`` SHORT, ``Sequence`` SHORT NOT NULL PRIMARY KEY ``File``)")
        $db.Exec("CREATE TABLE ``Media`` (``DiskId`` SHORT NOT NULL, ``LastSequence`` SHORT NOT NULL, ``DiskPrompt`` CHAR(64) LOCALIZABLE, ``Cabinet`` CHAR(255), ``VolumeLabel`` CHAR(32), ``Source`` CHAR(72) PRIMARY KEY ``DiskId``)")
        $db.Exec("CREATE TABLE ``Icon`` (``Name`` CHAR(72) NOT NULL, ``Data`` OBJECT NOT NULL PRIMARY KEY ``Name``)")
        $db.Exec("CREATE TABLE ``Shortcut`` (``Shortcut`` CHAR(72) NOT NULL, ``Directory_`` CHAR(72) NOT NULL, ``Name`` CHAR(128) NOT NULL LOCALIZABLE, ``Component_`` CHAR(72) NOT NULL, ``Target`` CHAR(72) NOT NULL, ``Arguments`` CHAR(255), ``Description`` CHAR(255) LOCALIZABLE, ``Hotkey`` SHORT, ``Icon_`` CHAR(72), ``IconIndex`` SHORT, ``ShowCmd`` SHORT, ``WkDir`` CHAR(72), ``DisplayResourceDLL`` CHAR(255), ``DisplayResourceId`` SHORT, ``DescriptionResourceDLL`` CHAR(255), ``DescriptionResourceId`` SHORT PRIMARY KEY ``Shortcut``)")
        $db.Exec("CREATE TABLE ``Registry`` (``Registry`` CHAR(72) NOT NULL, ``Root`` SHORT NOT NULL, ``Key`` CHAR(255) NOT NULL LOCALIZABLE, ``Name`` CHAR(255) LOCALIZABLE, ``Value`` LONGCHAR LOCALIZABLE, ``Component_`` CHAR(72) NOT NULL PRIMARY KEY ``Registry``)")
        $db.Exec("CREATE TABLE ``RemoveRegistry`` (``RemoveRegistry`` CHAR(72) NOT NULL, ``Root`` SHORT NOT NULL, ``Key`` CHAR(255) NOT NULL LOCALIZABLE, ``Name`` CHAR(255) LOCALIZABLE, ``Component_`` CHAR(72) NOT NULL PRIMARY KEY ``RemoveRegistry``)")
        $db.Exec("CREATE TABLE ``Upgrade`` (``UpgradeCode`` CHAR(38) NOT NULL, ``VersionMin`` CHAR(20), ``VersionMax`` CHAR(20), ``Language`` CHAR(255), ``Attributes`` LONG NOT NULL, ``Remove`` CHAR(255), ``ActionProperty`` CHAR(72) NOT NULL PRIMARY KEY ``UpgradeCode``, ``VersionMin``, ``VersionMax``, ``Language``, ``Attributes``)")
        $db.Exec("CREATE TABLE ``LaunchCondition`` (``Condition`` CHAR(255) NOT NULL, ``Description`` CHAR(255) NOT NULL LOCALIZABLE PRIMARY KEY ``Condition``)")
        $db.Exec("CREATE TABLE ``CustomAction`` (``Action`` CHAR(72) NOT NULL, ``Type`` SHORT NOT NULL, ``Source`` CHAR(72), ``Target`` CHAR(255), ``ExtendedType`` LONG PRIMARY KEY ``Action``)")

        # Sequence tables
        $db.Exec("CREATE TABLE ``InstallExecuteSequence`` (``Action`` CHAR(72) NOT NULL, ``Condition`` CHAR(255), ``Sequence`` SHORT PRIMARY KEY ``Action``)")
        $db.Exec("CREATE TABLE ``InstallUISequence`` (``Action`` CHAR(72) NOT NULL, ``Condition`` CHAR(255), ``Sequence`` SHORT PRIMARY KEY ``Action``)")
        $db.Exec("CREATE TABLE ``AdminExecuteSequence`` (``Action`` CHAR(72) NOT NULL, ``Condition`` CHAR(255), ``Sequence`` SHORT PRIMARY KEY ``Action``)")
        $db.Exec("CREATE TABLE ``AdminUISequence`` (``Action`` CHAR(72) NOT NULL, ``Condition`` CHAR(255), ``Sequence`` SHORT PRIMARY KEY ``Action``)")
        $db.Exec("CREATE TABLE ``AdvtExecuteSequence`` (``Action`` CHAR(72) NOT NULL, ``Condition`` CHAR(255), ``Sequence`` SHORT PRIMARY KEY ``Action``)")

        # UI tables
        $db.Exec("CREATE TABLE ``Binary`` (``Name`` CHAR(72) NOT NULL, ``Data`` OBJECT NOT NULL PRIMARY KEY ``Name``)")
        $db.Exec("CREATE TABLE ``TextStyle`` (``TextStyle`` CHAR(72) NOT NULL, ``FaceName`` CHAR(32) NOT NULL, ``Size`` SHORT NOT NULL, ``Color`` LONG, ``StyleBits`` SHORT PRIMARY KEY ``TextStyle``)")
        $db.Exec("CREATE TABLE ``CheckBox`` (``Property`` CHAR(72) NOT NULL, ``Value`` CHAR(64) PRIMARY KEY ``Property``)")
        $db.Exec("CREATE TABLE ``ListBox`` (``Property`` CHAR(72) NOT NULL, ``Order`` SHORT NOT NULL, ``Value`` CHAR(64) NOT NULL, ``Text`` CHAR(64) LOCALIZABLE PRIMARY KEY ``Property``, ``Order``)")
        $db.Exec("CREATE TABLE ``RadioButton`` (``Property`` CHAR(72) NOT NULL, ``Order`` SHORT NOT NULL, ``Value`` CHAR(64) NOT NULL, ``X`` SHORT NOT NULL, ``Y`` SHORT NOT NULL, ``Width`` SHORT NOT NULL, ``Height`` SHORT NOT NULL, ``Text`` CHAR(64) LOCALIZABLE, ``Help`` CHAR(50) LOCALIZABLE PRIMARY KEY ``Property``, ``Order``)")
        $db.Exec("CREATE TABLE ``Dialog`` (``Dialog`` CHAR(72) NOT NULL, ``HCentering`` SHORT NOT NULL, ``VCentering`` SHORT NOT NULL, ``Width`` SHORT NOT NULL, ``Height`` SHORT NOT NULL, ``Attributes`` LONG, ``Title`` CHAR(128) LOCALIZABLE, ``Control_First`` CHAR(50) NOT NULL, ``Control_Default`` CHAR(50), ``Control_Cancel`` CHAR(50) PRIMARY KEY ``Dialog``)")
        $db.Exec("CREATE TABLE ``Control`` (``Dialog_`` CHAR(72) NOT NULL, ``Control`` CHAR(50) NOT NULL, ``Type`` CHAR(20) NOT NULL, ``X`` SHORT NOT NULL, ``Y`` SHORT NOT NULL, ``Width`` SHORT NOT NULL, ``Height`` SHORT NOT NULL, ``Attributes`` LONG, ``Property`` CHAR(50), ``Text`` LONGCHAR LOCALIZABLE, ``Control_Next`` CHAR(50), ``Help`` CHAR(50) LOCALIZABLE PRIMARY KEY ``Dialog_``, ``Control``)")
        $db.Exec("CREATE TABLE ``ControlEvent`` (``Dialog_`` CHAR(72) NOT NULL, ``Control_`` CHAR(50) NOT NULL, ``Event`` CHAR(50) NOT NULL, ``Argument`` CHAR(255) NOT NULL, ``Condition`` CHAR(255) NOT NULL, ``Ordering`` SHORT PRIMARY KEY ``Dialog_``, ``Control_``, ``Event``, ``Argument``, ``Condition``)")
        $db.Exec("CREATE TABLE ``ControlCondition`` (``Dialog_`` CHAR(72) NOT NULL, ``Control_`` CHAR(50) NOT NULL, ``Action`` CHAR(50) NOT NULL, ``Condition`` CHAR(255) NOT NULL PRIMARY KEY ``Dialog_``, ``Control_``, ``Action``, ``Condition``)")
        $db.Exec("CREATE TABLE ``EventMapping`` (``Dialog_`` CHAR(72) NOT NULL, ``Control_`` CHAR(50) NOT NULL, ``Event`` CHAR(50) NOT NULL, ``Attribute`` CHAR(50) NOT NULL PRIMARY KEY ``Dialog_``, ``Control_``, ``Event``)")
        $db.Exec("CREATE TABLE ``ActionText`` (``Action`` CHAR(72) NOT NULL, ``Description`` LONGCHAR LOCALIZABLE, ``Template`` LONGCHAR LOCALIZABLE PRIMARY KEY ``Action``)")
        $db.Exec("CREATE TABLE ``Error`` (``Error`` SHORT NOT NULL, ``Message`` LONGCHAR LOCALIZABLE PRIMARY KEY ``Error``)")
        $db.Exec("CREATE TABLE ``UIText`` (``Key`` CHAR(72) NOT NULL, ``Text`` CHAR(255) LOCALIZABLE PRIMARY KEY ``Key``)")

        # --- Helper lambdas ---
        $addProp = { param([string]$k, [string]$v) $db.Insert("Property", @("Property","Value"), @($k,$v)) }
        $addDir  = { param($d, $p, $def) $db.Insert("Directory", @("Directory","Directory_Parent","DefaultDir"), @($d,$p,$def)) }
        $addComp = { param($c, $id, $dir, $attr, $cond, $kp) $db.Insert("Component", @("Component","ComponentId","Directory_","Attributes","Condition","KeyPath"), @($c,$id,$dir,[int]$attr,$cond,$kp)) }
        $addSeq  = { param($tbl, $act, $cond, $seq) $db.Insert($tbl, @("Action","Condition","Sequence"), @($act,$cond,[int]$seq)) }
        $addDlg  = { param($name, $w, $h, $attr, $title, $first, $def, $cancel) $db.Insert("Dialog", @("Dialog","HCentering","VCentering","Width","Height","Attributes","Title","Control_First","Control_Default","Control_Cancel"), @($name,50,50,[int]$w,[int]$h,[int]$attr,$title,$first,$def,$cancel)) }
        $addCtrl = { param($dlg, $name, $type, $x, $y, $w, $h, $attr, $prop, $text, $next, $help) $db.Insert("Control", @("Dialog_","Control","Type","X","Y","Width","Height","Attributes","Property","Text","Control_Next","Help"), @($dlg,$name,$type,[int]$x,[int]$y,[int]$w,[int]$h,[int]$attr,$prop,$text,$next,$help)) }
        $addEv   = { param($dlg, $ctrl, $ev, $arg, $cond, $ord) $db.Insert("ControlEvent", @("Dialog_","Control_","Event","Argument","Condition","Ordering"), @($dlg,$ctrl,$ev,$arg,$cond,[int]$ord)) }
        $addCond = { param($dlg, $ctrl, $act, $cond) $db.Insert("ControlCondition", @("Dialog_","Control_","Action","Condition"), @($dlg,$ctrl,$act,$cond)) }

        # --- Properties ---
        & $addProp "ProductCode" $productCode
        & $addProp "UpgradeCode" $upgradeCode
        & $addProp "ProductName" "MediaPeek"
        & $addProp "ProductVersion" $Version
        & $addProp "Manufacturer" "MediaPeek"
        & $addProp "ProductLanguage" "3082"
        & $addProp "ALLUSERS" "1"
        & $addProp "ARPPRODUCTICON" "MediaPeek.ico"
        & $addProp "ARPCOMMENTS" "Control multimedia nativo y liviano en la bandeja del sistema para Windows"
        if (-not [string]::IsNullOrWhiteSpace($RepoUrl)) {
            $cleanRepoUrl = $RepoUrl.Trim().TrimEnd('/')
            & $addProp "ARPURLINFOABOUT" $cleanRepoUrl
            & $addProp "ARPURLUPDATEINFO" "$cleanRepoUrl/releases"
        }
        & $addProp "ARPNOMODIFY" "1"
        & $addProp "SecureCustomProperties" "OLDERVERSIONBEINGUPGRADED;NEWERVERSIONDETECTED;CREATE_DESKTOP_SHORTCUT;LAUNCH_MEDIAPEEK"
        & $addProp "LAUNCH_MEDIAPEEK" "1"
        & $addProp "DefaultUIFont" "DlgFont8"
        & $addProp "ErrorDialog" "ErrorDlg"
        & $addProp "MsiRMFilesInUse_Shutdown" "RMShutdown"

        # --- Directories ---
        & $addDir "TARGETDIR" $null "SourceDir"
        & $addDir "ProgramFiles64Folder" "TARGETDIR" "."
        & $addDir "INSTALLFOLDER" "ProgramFiles64Folder" "MediaPeek"
        & $addDir "ProgramMenuFolder" "TARGETDIR" "."
        & $addDir "DesktopFolder" "TARGETDIR" "."

        # --- Feature ---
        $db.Insert("Feature",
            @("Feature","Feature_Parent","Title","Description","Display","Level","Directory_","Attributes"),
            @("MainFeature",$null,"MediaPeek","Control multimedia nativo para la bandeja del sistema de Windows",1,1,"INSTALLFOLDER",0))

        # --- Components (64-bit flag 256; RegistryKeyPath flag 4 -> 260) ---
        & $addComp "MediaPeekMainComponent"     "{9A1C4E72-6B83-4F2D-A915-3C7E8D2F1A01}" "INSTALLFOLDER" 256 $null "MediaPeekExe"
        & $addComp "StartMenuShortcutComponent" "{9A1C4E72-6B83-4F2D-A915-3C7E8D2F1A02}" "INSTALLFOLDER" 260 $null "RegStartMenuShortcut"
        & $addComp "DesktopShortcutComponent"   "{9A1C4E72-6B83-4F2D-A915-3C7E8D2F1A03}" "INSTALLFOLDER" 260 "CREATE_DESKTOP_SHORTCUT" "RegDesktopShortcut"
        & $addComp "StartupCleanupComponent"    "{9A1C4E72-6B83-4F2D-A915-3C7E8D2F1A04}" "INSTALLFOLDER" 260 $null "RegUserInstallMarker"

        $db.Insert("FeatureComponents", @("Feature_","Component_"), @("MainFeature","MediaPeekMainComponent"))
        $db.Insert("FeatureComponents", @("Feature_","Component_"), @("MainFeature","StartMenuShortcutComponent"))
        $db.Insert("FeatureComponents", @("Feature_","Component_"), @("MainFeature","DesktopShortcutComponent"))
        $db.Insert("FeatureComponents", @("Feature_","Component_"), @("MainFeature","StartupCleanupComponent"))

        # --- File & Embedded Cabinet ---
        # Attributes 512 = msidbFileAttributesVital (package compression is declared in SummaryInfo WordCount=2)
        $db.Insert("File",
            @("File","Component_","FileName","FileSize","Version","Language","Attributes","Sequence"),
            @("MediaPeekExe","MediaPeekMainComponent","MediaPeek.exe",$exeSize,$exeVersion,$exeLang,512,1))

        $db.Insert("Media",
            @("DiskId","LastSequence","DiskPrompt","Cabinet","VolumeLabel","Source"),
            @(1,1,$null,"#$cabName",$null,$null))

        $db.InsertStream("_Streams", "Name", "Data", $cabName, $cabPath)

        # --- Icons (ARP icon in Icon table; Dialog UI icon in Binary table) ---
        $db.InsertStream("Icon", "Name", "Data", "MediaPeek.ico", $IconPath)
        $db.InsertStream("Binary", "Name", "Data", "MediaPeekIco", $IconPath)

        # --- Shortcuts (non-advertised pointing to [#MediaPeekExe], using MediaPeek.exe's embedded icon) ---
        $db.Insert("Shortcut",
            @("Shortcut","Directory_","Name","Component_","Target","Arguments","Description","Hotkey","Icon_","IconIndex","ShowCmd","WkDir","DisplayResourceDLL","DisplayResourceId","DescriptionResourceDLL","DescriptionResourceId"),
            @("StartMenuShortcut","ProgramMenuFolder","MediaPeek","StartMenuShortcutComponent","[#MediaPeekExe]",$null,"MediaPeek - Control multimedia en la bandeja del sistema",$null,$null,$null,1,"INSTALLFOLDER",$null,$null,$null,$null))

        $db.Insert("Shortcut",
            @("Shortcut","Directory_","Name","Component_","Target","Arguments","Description","Hotkey","Icon_","IconIndex","ShowCmd","WkDir","DisplayResourceDLL","DisplayResourceId","DescriptionResourceDLL","DescriptionResourceId"),
            @("DesktopShortcut","DesktopFolder","MediaPeek","DesktopShortcutComponent","[#MediaPeekExe]",$null,"MediaPeek - Control multimedia en la bandeja del sistema",$null,$null,$null,1,"INSTALLFOLDER",$null,$null,$null,$null))

        # --- Registry & Uninstall Cleanup ---
        $db.Insert("Registry",
            @("Registry","Root","Key","Name","Value","Component_"),
            @("RegInstalledVersion",2,"Software\MediaPeek","Version","[ProductVersion]","MediaPeekMainComponent"))
        $db.Insert("Registry",
            @("Registry","Root","Key","Name","Value","Component_"),
            @("RegInstallDir",2,"Software\MediaPeek","InstallDir","[INSTALLFOLDER]","MediaPeekMainComponent"))
        $db.Insert("Registry",
            @("Registry","Root","Key","Name","Value","Component_"),
            @("RegStartMenuShortcut",1,"Software\MediaPeek","StartMenuShortcut","1","StartMenuShortcutComponent"))
        $db.Insert("Registry",
            @("Registry","Root","Key","Name","Value","Component_"),
            @("RegDesktopShortcut",1,"Software\MediaPeek","DesktopShortcut","1","DesktopShortcutComponent"))
        $db.Insert("Registry",
            @("Registry","Root","Key","Name","Value","Component_"),
            @("RegUserInstallMarker",1,"Software\MediaPeek","Installed","1","StartupCleanupComponent"))
        $db.Insert("RemoveRegistry",
            @("RemoveRegistry","Root","Key","Name","Component_"),
            @("RemRunMediaPeek",1,"Software\Microsoft\Windows\CurrentVersion\Run","MediaPeek","StartupCleanupComponent"))
        $db.Insert("RemoveRegistry",
            @("RemoveRegistry","Root","Key","Name","Component_"),
            @("RemRunLegacyMultiControl",1,"Software\Microsoft\Windows\CurrentVersion\Run","MultiControl","StartupCleanupComponent"))

        # --- Major Upgrade & Launch Conditions ---
        $db.Insert("Upgrade",
            @("UpgradeCode","VersionMin","VersionMax","Language","Attributes","Remove","ActionProperty"),
            @($upgradeCode,$null,$Version,$null,1,$null,"OLDERVERSIONBEINGUPGRADED"))
        $db.Insert("Upgrade",
            @("UpgradeCode","VersionMin","VersionMax","Language","Attributes","Remove","ActionProperty"),
            @($upgradeCode,$Version,$null,$null,2,$null,"NEWERVERSIONDETECTED"))

        $db.Insert("LaunchCondition", @("Condition","Description"), @("NOT NEWERVERSIONDETECTED","Ya hay una versión más reciente de [ProductName] instalada en este equipo."))
        $db.Insert("LaunchCondition", @("Condition","Description"), @("VersionNT64 >= 603","[ProductName] requiere Windows 10 u 11 de 64 bits."))

        # --- CustomAction: Launch installed MediaPeek.exe asynchronously on Finish ---
        # Type 210 = 18 (Exe from File table) + 64 (Continue/ignore exit code) + 128 (Async)
        $db.Insert("CustomAction",
            @("Action","Type","Source","Target","ExtendedType"),
            @("LaunchMediaPeek",210,"MediaPeekExe","",$null))

        # --- Sequences ---
        & $addSeq "InstallExecuteSequence" "FindRelatedProducts"    $null 25
        & $addSeq "InstallExecuteSequence" "LaunchConditions"       $null 100
        & $addSeq "InstallExecuteSequence" "ValidateProductID"      $null 700
        & $addSeq "InstallExecuteSequence" "CostInitialize"         $null 800
        & $addSeq "InstallExecuteSequence" "FileCost"               $null 900
        & $addSeq "InstallExecuteSequence" "CostFinalize"           $null 1000
        & $addSeq "InstallExecuteSequence" "InstallValidate"        $null 1400
        & $addSeq "InstallExecuteSequence" "InstallInitialize"      $null 1500
        & $addSeq "InstallExecuteSequence" "RemoveExistingProducts" $null 1525
        & $addSeq "InstallExecuteSequence" "ProcessComponents"      $null 1600
        & $addSeq "InstallExecuteSequence" "UnpublishFeatures"      $null 1800
        & $addSeq "InstallExecuteSequence" "RemoveRegistryValues"   $null 2600
        & $addSeq "InstallExecuteSequence" "RemoveShortcuts"        $null 3200
        & $addSeq "InstallExecuteSequence" "RemoveFiles"            $null 3500
        & $addSeq "InstallExecuteSequence" "RemoveFolders"          $null 3600
        & $addSeq "InstallExecuteSequence" "CreateFolders"          $null 3700
        & $addSeq "InstallExecuteSequence" "InstallFiles"           $null 4000
        & $addSeq "InstallExecuteSequence" "CreateShortcuts"        $null 4500
        & $addSeq "InstallExecuteSequence" "WriteRegistryValues"    $null 5000
        & $addSeq "InstallExecuteSequence" "RegisterUser"           $null 6000
        & $addSeq "InstallExecuteSequence" "RegisterProduct"        $null 6100
        & $addSeq "InstallExecuteSequence" "PublishFeatures"        $null 6300
        & $addSeq "InstallExecuteSequence" "PublishProduct"         $null 6400
        & $addSeq "InstallExecuteSequence" "InstallFinalize"        $null 6600

        & $addSeq "AdminExecuteSequence" "CostInitialize"      $null 800
        & $addSeq "AdminExecuteSequence" "FileCost"            $null 900
        & $addSeq "AdminExecuteSequence" "CostFinalize"        $null 1000
        & $addSeq "AdminExecuteSequence" "InstallValidate"     $null 1400
        & $addSeq "AdminExecuteSequence" "InstallInitialize"   $null 1500
        & $addSeq "AdminExecuteSequence" "InstallAdminPackage" $null 3900
        & $addSeq "AdminExecuteSequence" "InstallFiles"        $null 4000
        & $addSeq "AdminExecuteSequence" "InstallFinalize"     $null 6600

        & $addSeq "AdminUISequence" "ExitDlg"        $null -1
        & $addSeq "AdminUISequence" "UserExit"       $null -2
        & $addSeq "AdminUISequence" "FatalError"     $null -3
        & $addSeq "AdminUISequence" "CostInitialize" $null 800
        & $addSeq "AdminUISequence" "FileCost"       $null 900
        & $addSeq "AdminUISequence" "CostFinalize"   $null 1000
        & $addSeq "AdminUISequence" "ExecuteAction"  $null 1300

        & $addSeq "AdvtExecuteSequence" "CostInitialize"    $null 800
        & $addSeq "AdvtExecuteSequence" "CostFinalize"      $null 1000
        & $addSeq "AdvtExecuteSequence" "InstallValidate"   $null 1400
        & $addSeq "AdvtExecuteSequence" "InstallInitialize" $null 1500
        & $addSeq "AdvtExecuteSequence" "PublishFeatures"   $null 6300
        & $addSeq "AdvtExecuteSequence" "PublishProduct"    $null 6400
        & $addSeq "AdvtExecuteSequence" "InstallFinalize"   $null 6600

        & $addSeq "InstallUISequence" "ExitDlg"             $null -1
        & $addSeq "InstallUISequence" "UserExit"            $null -2
        & $addSeq "InstallUISequence" "FatalError"          $null -3
        & $addSeq "InstallUISequence" "FindRelatedProducts" $null 25
        & $addSeq "InstallUISequence" "LaunchConditions"    $null 100
        & $addSeq "InstallUISequence" "CostInitialize"      $null 800
        & $addSeq "InstallUISequence" "FileCost"            $null 900
        & $addSeq "InstallUISequence" "CostFinalize"        $null 1000
        & $addSeq "InstallUISequence" "WelcomeDlg"          "NOT Installed" 1200
        & $addSeq "InstallUISequence" "MaintenanceDlg"      "Installed AND NOT RESUME AND NOT Preselected" 1210
        & $addSeq "InstallUISequence" "ProgressDlg"         $null 1290
        & $addSeq "InstallUISequence" "ExecuteAction"       $null 1300

        # --- Text Styles ---
        $db.Insert("TextStyle", @("TextStyle","FaceName","Size","Color","StyleBits"), @("DlgFont8","Segoe UI",9,$null,0))
        $db.Insert("TextStyle", @("TextStyle","FaceName","Size","Color","StyleBits"), @("DlgFontBold8","Segoe UI",9,$null,1))
        $db.Insert("TextStyle", @("TextStyle","FaceName","Size","Color","StyleBits"), @("DlgTitleFont","Segoe UI",12,$null,1))
        $db.Insert("TextStyle", @("TextStyle","FaceName","Size","Color","StyleBits"), @("DlgSubFont","Segoe UI",9,5592405,0))

        # --- CheckBox & RadioButton definitions ---
        $db.Insert("CheckBox", @("Property","Value"), @("CREATE_DESKTOP_SHORTCUT","1"))
        $db.Insert("CheckBox", @("Property","Value"), @("LAUNCH_MEDIAPEEK","1"))

        $db.Insert("RadioButton", @("Property","Order","Value","X","Y","Width","Height","Text","Help"),
            @("MsiRMFilesInUse_Shutdown",1,"RMShutdown",0,0,320,17,"Cerrar las aplicaciones y reiniciarlas al finalizar.",$null))
        $db.Insert("RadioButton", @("Property","Order","Value","X","Y","Width","Height","Text","Help"),
            @("MsiRMFilesInUse_Shutdown",2,"RMNoShutdown",0,20,320,17,"No cerrar las aplicaciones (puede requerir reiniciar).",$null))

        # Common Dialog/Control flags
        $dlgModal      = 3       # Visible | Modal
        $dlgModeless   = 1       # Visible (Modeless for ProgressDlg)
        $dlgError      = 65539   # Visible | Modal | ErrorModal
        $ctrlVisible   = 3       # Visible | Enabled
        $ctrlText      = 196611  # Visible | Enabled | Transparent (0x30003)
        $ctrlLine      = 1       # Visible
        $ctrlIcon32    = 5242881 # Visible | FixedSize | IconSize32
        $ctrlShieldBtn = 8388611 # Visible | Enabled | ElevationShield (0x800003)

        # =====================================================================
        # Dialog 1: WelcomeDlg (Fresh install / upgrade)
        # =====================================================================
        & $addDlg "WelcomeDlg" 370 270 $dlgModal "Instalador de [ProductName] [ProductVersion]" "InstallBtn" "InstallBtn" "CancelBtn"
        & $addCtrl "WelcomeDlg" "HeaderIcon"    "Icon"       322 10  32  32 $ctrlIcon32 $null "MediaPeekIco" $null $null
        & $addCtrl "WelcomeDlg" "HeaderTitle"   "Text"        20 10 290  20 $ctrlText   $null "{\DlgTitleFont}Instalar [ProductName]" $null $null
        & $addCtrl "WelcomeDlg" "HeaderSub"     "Text"        20 29 290  15 $ctrlText   $null "{\DlgSubFont}Control multimedia nativo para Windows (64 bits)" $null $null
        & $addCtrl "WelcomeDlg" "TopLine"       "Line"         0 52 370   0 $ctrlLine   $null $null $null $null

        & $addCtrl "WelcomeDlg" "IntroText"     "Text"        20 68 330  36 $ctrlText   $null "Este asistente instalará [ProductName] [ProductVersion] en tu equipo. Podrás abrir MediaPeek en cualquier momento con Ctrl + Alt + M o desde la bandeja del sistema." $null $null
        & $addCtrl "WelcomeDlg" "PathLabel"     "Text"        20 112 330 14 $ctrlText   $null "{\DlgFontBold8}Carpeta de instalación:" $null $null
        & $addCtrl "WelcomeDlg" "PathValue"     "Text"        20 128 330 16 $ctrlText   $null "[INSTALLFOLDER]" $null $null
        & $addCtrl "WelcomeDlg" "DesktopCheck"  "CheckBox"    20 158 310 18 $ctrlVisible "CREATE_DESKTOP_SHORTCUT" "Crear acceso directo en el Escritorio" "InstallBtn" $null
        & $addCtrl "WelcomeDlg" "NoteText"      "Text"        20 190 330 28 $ctrlText   $null "{\DlgSubFont}Si ya tienes una versión anterior de [ProductName] instalada, se actualizará automáticamente conservando tu configuración." $null $null

        & $addCtrl "WelcomeDlg" "BottomLine"    "Line"         0 234 370  0 $ctrlLine   $null $null $null $null
        & $addCtrl "WelcomeDlg" "InstallBtn"    "PushButton" 236 243  60 18 $ctrlShieldBtn $null "&Instalar" "CancelBtn" $null
        & $addCtrl "WelcomeDlg" "CancelBtn"     "PushButton" 304 243  56 18 $ctrlVisible   $null "&Cancelar" "DesktopCheck" $null

        & $addEv "WelcomeDlg" "InstallBtn" "EndDialog"   "Return"    "1" 1
        & $addEv "WelcomeDlg" "CancelBtn"  "SpawnDialog" "CancelDlg" "1" 1

        # =====================================================================
        # Dialog 2: MaintenanceDlg (Already installed: Repair / Uninstall)
        # =====================================================================
        & $addDlg "MaintenanceDlg" 370 270 $dlgModal "Mantenimiento de [ProductName] [ProductVersion]" "RemoveBtn" "RemoveBtn" "CancelBtn"
        & $addCtrl "MaintenanceDlg" "HeaderIcon"  "Icon"       322 10  32  32 $ctrlIcon32 $null "MediaPeekIco" $null $null
        & $addCtrl "MaintenanceDlg" "HeaderTitle" "Text"        20 10 290  20 $ctrlText   $null "{\DlgTitleFont}[ProductName] ya está instalado" $null $null
        & $addCtrl "MaintenanceDlg" "HeaderSub"   "Text"        20 29 290  15 $ctrlText   $null "{\DlgSubFont}Elige si deseas reparar o desinstalar la aplicación" $null $null
        & $addCtrl "MaintenanceDlg" "TopLine"     "Line"         0 52 370   0 $ctrlLine   $null $null $null $null

        & $addCtrl "MaintenanceDlg" "BodyText"    "Text"        20 74 330  40 $ctrlText   $null "Puedes reparar los archivos y accesos directos de [ProductName] [ProductVersion], o desinstalarlo completamente de este equipo." $null $null
        & $addCtrl "MaintenanceDlg" "PathInfo"    "Text"        20 124 330 20 $ctrlText   $null "{\DlgSubFont}Ubicación: [INSTALLFOLDER]" $null $null

        & $addCtrl "MaintenanceDlg" "BottomLine"  "Line"         0 234 370  0 $ctrlLine   $null $null $null $null
        & $addCtrl "MaintenanceDlg" "RepairBtn"   "PushButton" 156 243  66 18 $ctrlShieldBtn $null "&Reparar" "RemoveBtn" $null
        & $addCtrl "MaintenanceDlg" "RemoveBtn"   "PushButton" 228 243  70 18 $ctrlShieldBtn $null "&Desinstalar" "CancelBtn" $null
        & $addCtrl "MaintenanceDlg" "CancelBtn"   "PushButton" 304 243  56 18 $ctrlVisible   $null "&Cancelar" "RepairBtn" $null

        & $addEv "MaintenanceDlg" "RepairBtn" "[REINSTALL]"     "ALL"    "1" 1
        & $addEv "MaintenanceDlg" "RepairBtn" "[REINSTALLMODE]" "omus"   "1" 2
        & $addEv "MaintenanceDlg" "RepairBtn" "EndDialog"       "Return" "1" 3

        & $addEv "MaintenanceDlg" "RemoveBtn" "[REMOVE]"        "ALL"    "1" 1
        & $addEv "MaintenanceDlg" "RemoveBtn" "EndDialog"       "Return" "1" 2

        & $addEv "MaintenanceDlg" "CancelBtn" "SpawnDialog" "CancelDlg" "1" 1

        # =====================================================================
        # Dialog 3: ProgressDlg (Modeless live progress)
        # =====================================================================
        & $addDlg "ProgressDlg" 370 270 $dlgModeless "Instalador de [ProductName]" "CancelBtn" "CancelBtn" "CancelBtn"
        & $addCtrl "ProgressDlg" "HeaderIcon"   "Icon"        322 10  32  32 $ctrlIcon32 $null "MediaPeekIco" $null $null
        & $addCtrl "ProgressDlg" "HeaderTitle"  "Text"         20 10 290  20 $ctrlText   $null "{\DlgTitleFont}Procesando [ProductName]" $null $null
        & $addCtrl "ProgressDlg" "HeaderSub"    "Text"         20 29 290  15 $ctrlText   $null "{\DlgSubFont}Espera un momento mientras Windows Installer realiza los cambios..." $null $null
        & $addCtrl "ProgressDlg" "TopLine"      "Line"          0 52 370   0 $ctrlLine   $null $null $null $null

        & $addCtrl "ProgressDlg" "StatusLabel"  "Text"         20 92 330  16 $ctrlText   $null "Preparando..." $null $null
        & $addCtrl "ProgressDlg" "ProgressBar"  "ProgressBar"  20 114 330 14 65537       $null "Progreso" $null $null
        & $addCtrl "ProgressDlg" "DetailLabel"  "Text"         20 136 330 16 $ctrlText   $null "" $null $null

        & $addCtrl "ProgressDlg" "BottomLine"   "Line"          0 234 370  0 $ctrlLine   $null $null $null $null
        & $addCtrl "ProgressDlg" "CancelBtn"    "PushButton"  304 243  56 18 $ctrlVisible $null "&Cancelar" "CancelBtn" $null

        & $addEv "ProgressDlg" "CancelBtn" "SpawnDialog" "CancelDlg" "1" 1

        $db.Insert("EventMapping", @("Dialog_","Control_","Event","Attribute"), @("ProgressDlg","ProgressBar","SetProgress","Progress"))
        $db.Insert("EventMapping", @("Dialog_","Control_","Event","Attribute"), @("ProgressDlg","StatusLabel","ActionText","Text"))
        $db.Insert("EventMapping", @("Dialog_","Control_","Event","Attribute"), @("ProgressDlg","DetailLabel","ActionData","Text"))

        # =====================================================================
        # Dialog 4: ExitDlg (Completion + optional Launch MediaPeek checkbox)
        # =====================================================================
        & $addDlg "ExitDlg" 370 270 $dlgModal "Instalador de [ProductName] [ProductVersion]" "FinishBtn" "FinishBtn" "FinishBtn"
        & $addCtrl "ExitDlg" "HeaderIcon"      "Icon"       322 10  32  32 $ctrlIcon32 $null "MediaPeekIco" $null $null
        & $addCtrl "ExitDlg" "TitleInstall"    "Text"        20 10 290  20 $ctrlText   $null "{\DlgTitleFont}Instalación completada" $null $null
        & $addCtrl "ExitDlg" "TitleRemove"     "Text"        20 10 290  20 $ctrlText   $null "{\DlgTitleFont}Desinstalación completada" $null $null
        & $addCtrl "ExitDlg" "HeaderSub"       "Text"        20 29 290  15 $ctrlText   $null "{\DlgSubFont}[ProductName] [ProductVersion]" $null $null
        & $addCtrl "ExitDlg" "TopLine"         "Line"         0 52 370   0 $ctrlLine   $null $null $null $null

        & $addCtrl "ExitDlg" "BodyInstall"     "Text"        20 74 330  36 $ctrlText   $null "[ProductName] se ha instalado correctamente en tu equipo. Pulsa Finalizar para cerrar el asistente." $null $null
        & $addCtrl "ExitDlg" "BodyRemove"      "Text"        20 74 330  36 $ctrlText   $null "[ProductName] se ha desinstalado correctamente de este equipo. Pulsa Finalizar para cerrar el asistente." $null $null
        & $addCtrl "ExitDlg" "LaunchCheck"     "CheckBox"    20 124 310 18 $ctrlVisible "LAUNCH_MEDIAPEEK" "Ejecutar [ProductName] ahora" "FinishBtn" $null

        & $addCtrl "ExitDlg" "BottomLine"      "Line"         0 234 370  0 $ctrlLine   $null $null $null $null
        & $addCtrl "ExitDlg" "FinishBtn"       "PushButton" 296 243  64 18 $ctrlVisible $null "&Finalizar" "LaunchCheck" $null

        & $addCond "ExitDlg" "TitleInstall" "Hide" "REMOVE"
        & $addCond "ExitDlg" "TitleRemove"  "Hide" "NOT REMOVE"
        & $addCond "ExitDlg" "BodyInstall"  "Hide" "REMOVE"
        & $addCond "ExitDlg" "BodyRemove"   "Hide" "NOT REMOVE"
        & $addCond "ExitDlg" "LaunchCheck"  "Hide" "Installed OR REMOVE"

        & $addEv "ExitDlg" "FinishBtn" "DoAction"  "LaunchMediaPeek" "LAUNCH_MEDIAPEEK = `"1`" AND NOT Installed AND NOT REMOVE" 1
        & $addEv "ExitDlg" "FinishBtn" "EndDialog" "Return"          "1" 2

        # =====================================================================
        # Dialog 5: UserExit
        # =====================================================================
        & $addDlg "UserExit" 370 270 $dlgModal "Instalador de [ProductName]" "FinishBtn" "FinishBtn" "FinishBtn"
        & $addCtrl "UserExit" "HeaderIcon"  "Icon"       322 10  32  32 $ctrlIcon32 $null "MediaPeekIco" $null $null
        & $addCtrl "UserExit" "HeaderTitle" "Text"        20 10 290  20 $ctrlText   $null "{\DlgTitleFont}Instalación cancelada" $null $null
        & $addCtrl "UserExit" "TopLine"     "Line"         0 52 370   0 $ctrlLine   $null $null $null $null
        & $addCtrl "UserExit" "BodyText"    "Text"        20 74 330  40 $ctrlText   $null "La instalación de [ProductName] fue cancelada antes de completarse. No se modificó el sistema." $null $null
        & $addCtrl "UserExit" "BottomLine"  "Line"         0 234 370  0 $ctrlLine   $null $null $null $null
        & $addCtrl "UserExit" "FinishBtn"   "PushButton" 296 243  64 18 $ctrlVisible $null "&Finalizar" "FinishBtn" $null
        & $addEv "UserExit" "FinishBtn" "EndDialog" "Exit" "1" 1

        # =====================================================================
        # Dialog 6: FatalError
        # =====================================================================
        & $addDlg "FatalError" 370 270 $dlgModal "Instalador de [ProductName]" "FinishBtn" "FinishBtn" "FinishBtn"
        & $addCtrl "FatalError" "HeaderIcon"  "Icon"       322 10  32  32 $ctrlIcon32 $null "MediaPeekIco" $null $null
        & $addCtrl "FatalError" "HeaderTitle" "Text"        20 10 290  20 $ctrlText   $null "{\DlgTitleFont}Error en la instalación" $null $null
        & $addCtrl "FatalError" "TopLine"     "Line"         0 52 370   0 $ctrlLine   $null $null $null $null
        & $addCtrl "FatalError" "BodyText"    "Text"        20 74 330  48 $ctrlText   $null "El asistente de [ProductName] finalizó prematuramente debido a un error. Tu sistema no se ha modificado. Puedes volver a ejecutar el instalador más tarde." $null $null
        & $addCtrl "FatalError" "BottomLine"  "Line"         0 234 370  0 $ctrlLine   $null $null $null $null
        & $addCtrl "FatalError" "FinishBtn"   "PushButton" 296 243  64 18 $ctrlVisible $null "&Finalizar" "FinishBtn" $null
        & $addEv "FatalError" "FinishBtn" "EndDialog" "Exit" "1" 1

        # =====================================================================
        # Dialog 7: CancelDlg
        # =====================================================================
        & $addDlg "CancelDlg" 260 85 $dlgModal "Cancelar instalación" "NoBtn" "NoBtn" "NoBtn"
        & $addCtrl "CancelDlg" "Text"   "Text"        18 15 224 30 $ctrlText    $null "¿Seguro que deseas cancelar la instalación de [ProductName]?" $null $null
        & $addCtrl "CancelDlg" "YesBtn" "PushButton" 132 56  56 18 $ctrlVisible $null "&Sí" "NoBtn" $null
        & $addCtrl "CancelDlg" "NoBtn"  "PushButton" 194 56  56 18 $ctrlVisible $null "&No" "YesBtn" $null
        & $addEv "CancelDlg" "YesBtn" "EndDialog" "Exit"   "1" 1
        & $addEv "CancelDlg" "NoBtn"  "EndDialog" "Return" "1" 1

        # =====================================================================
        # Dialog 8: ErrorDlg (Required standard ICE20 modal)
        # =====================================================================
        & $addDlg "ErrorDlg" 270 105 $dlgError "Instalador de [ProductName]" "ErrorText" $null $null
        & $addCtrl "ErrorDlg" "ErrorText" "Text"       16 14 238 56 $ctrlText    $null "Mensaje de información" $null $null
        & $addCtrl "ErrorDlg" "Y"         "PushButton" 100 80  56 17 $ctrlVisible $null "&Sí"        $null $null
        & $addCtrl "ErrorDlg" "N"         "PushButton" 100 80  56 17 $ctrlVisible $null "&No"        $null $null
        & $addCtrl "ErrorDlg" "O"         "PushButton" 100 80  56 17 $ctrlVisible $null "&Aceptar"   $null $null
        & $addCtrl "ErrorDlg" "C"         "PushButton" 100 80  56 17 $ctrlVisible $null "&Cancelar"  $null $null
        & $addCtrl "ErrorDlg" "R"         "PushButton" 100 80  56 17 $ctrlVisible $null "&Reintentar" $null $null
        & $addCtrl "ErrorDlg" "I"         "PushButton" 100 80  56 17 $ctrlVisible $null "&Omitir"    $null $null
        & $addCtrl "ErrorDlg" "A"         "PushButton" 100 80  56 17 $ctrlVisible $null "&Anular"    $null $null

        & $addEv "ErrorDlg" "Y" "EndDialog" "ErrorYes"    "1" 1
        & $addEv "ErrorDlg" "N" "EndDialog" "ErrorNo"     "1" 1
        & $addEv "ErrorDlg" "O" "EndDialog" "ErrorOk"     "1" 1
        & $addEv "ErrorDlg" "C" "EndDialog" "ErrorCancel" "1" 1
        & $addEv "ErrorDlg" "R" "EndDialog" "ErrorRetry"  "1" 1
        & $addEv "ErrorDlg" "I" "EndDialog" "ErrorIgnore" "1" 1
        & $addEv "ErrorDlg" "A" "EndDialog" "ErrorAbort"  "1" 1

        # =====================================================================
        # Dialog 9: FilesInUse (Required standard ICE20 modal)
        # =====================================================================
        & $addDlg "FilesInUse" 370 270 19 "Archivos en uso" "Retry" "Retry" "Exit"
        & $addCtrl "FilesInUse" "HeaderTitle" "Text"        20 12 330  18 $ctrlText    $null "{\DlgTitleFont}Archivos en uso" $null $null
        & $addCtrl "FilesInUse" "TopLine"     "Line"         0 44 370   0 $ctrlLine    $null $null $null $null
        & $addCtrl "FilesInUse" "Desc"        "Text"        20 56 330  26 $ctrlText    $null "Las siguientes aplicaciones están usando archivos que deben actualizarse. Ciérralas y pulsa Reintentar." $null $null
        & $addCtrl "FilesInUse" "List"        "ListBox"     20 88 330 132 7            "FileInUseProcess" $null "Retry" $null
        & $addCtrl "FilesInUse" "BottomLine"  "Line"         0 234 370  0 $ctrlLine    $null $null $null $null
        & $addCtrl "FilesInUse" "Retry"       "PushButton" 174 243  60 18 $ctrlVisible $null "&Reintentar" "Ignore" $null
        & $addCtrl "FilesInUse" "Ignore"      "PushButton" 240 243  58 18 $ctrlVisible $null "&Omitir" "Exit" $null
        & $addCtrl "FilesInUse" "Exit"        "PushButton" 304 243  56 18 $ctrlVisible $null "&Cancelar" "List" $null

        & $addEv "FilesInUse" "Retry"  "EndDialog" "Retry"  "1" 1
        & $addEv "FilesInUse" "Ignore" "EndDialog" "Ignore" "1" 1
        & $addEv "FilesInUse" "Exit"   "EndDialog" "Exit"   "1" 1

        # =====================================================================
        # Dialog 10: MsiRMFilesInUse (Windows Restart Manager dialog)
        # =====================================================================
        & $addDlg "MsiRMFilesInUse" 370 270 19 "Archivos en uso" "OK" "OK" "Cancel"
        & $addCtrl "MsiRMFilesInUse" "HeaderTitle"    "Text"             20 12 330  18 $ctrlText    $null "{\DlgTitleFont}Archivos en uso" $null $null
        & $addCtrl "MsiRMFilesInUse" "TopLine"        "Line"              0 44 370   0 $ctrlLine    $null $null $null $null
        & $addCtrl "MsiRMFilesInUse" "Desc"           "Text"             20 54 330  24 $ctrlText    $null "Las siguientes aplicaciones están usando archivos que necesitan actualizarse:" $null $null
        & $addCtrl "MsiRMFilesInUse" "List"           "ListBox"          20 82 330  94 7            "FileInUseProcess" $null "ShutdownOption" $null
        & $addCtrl "MsiRMFilesInUse" "ShutdownOption" "RadioButtonGroup" 20 184 330 42 $ctrlVisible "MsiRMFilesInUse_Shutdown" $null "OK" $null
        & $addCtrl "MsiRMFilesInUse" "BottomLine"     "Line"              0 234 370  0 $ctrlLine    $null $null $null $null
        & $addCtrl "MsiRMFilesInUse" "OK"             "PushButton"      240 243  58 18 $ctrlVisible $null "&Aceptar" "Cancel" $null
        & $addCtrl "MsiRMFilesInUse" "Cancel"         "PushButton"      304 243  56 18 $ctrlVisible $null "&Cancelar" "List" $null

        & $addEv "MsiRMFilesInUse" "OK"     "RMShutdownAndRestart" "0" "MsiRMFilesInUse_Shutdown = `"RMShutdown`"" 1
        & $addEv "MsiRMFilesInUse" "OK"     "EndDialog"            "Return" "1" 2
        & $addEv "MsiRMFilesInUse" "Cancel" "EndDialog"            "Exit"   "1" 1

        # --- ActionText (Spanish live status messages) ---
        $actionTexts = @(
            @("CostInitialize",         "Calculando requisitos de espacio...", $null),
            @("FileCost",               "Calculando espacio necesario...", $null),
            @("CostFinalize",           "Verificando espacio disponible...", $null),
            @("FindRelatedProducts",    "Buscando versiones instaladas...", $null),
            @("InstallValidate",        "Validando instalación...", $null),
            @("RemoveExistingProducts", "Actualizando versión anterior de MediaPeek...", $null),
            @("InstallFiles",           "Copiando archivos nuevos...", "Archivo: [1]"),
            @("RemoveFiles",            "Eliminando archivos...", "Archivo: [1]"),
            @("CreateShortcuts",        "Creando accesos directos...", "Acceso directo: [1]"),
            @("RemoveShortcuts",        "Eliminando accesos directos...", "Acceso directo: [1]"),
            @("WriteRegistryValues",    "Registrando configuración del sistema...", $null),
            @("RemoveRegistryValues",   "Limpiando entradas del registro...", $null),
            @("RegisterProduct",        "Registrando MediaPeek en Windows...", $null),
            @("PublishFeatures",        "Publicando características...", $null),
            @("PublishProduct",         "Publicando información del producto...", $null),
            @("Rollback",               "Revirtiendo cambios...", $null)
        )
        foreach ($at in $actionTexts) {
            $db.Insert("ActionText", @("Action","Description","Template"), $at)
        }

        # --- Standard Error table (Spanish) ---
        $errors = @(
            @(0,    "{{Error grave: }}"),
            @(1,    "{{Error [1]. }}"),
            @(2,    "Advertencia [1]. "),
            @(4,    "Información [1]. "),
            @(5,    "El instalador encontró un error inesperado al instalar este paquete. Código de error: [1]."),
            @(9,    "{{Disco lleno: }}"),
            @(10,   "Acción [Time]: [1]. [2]"),
            @(11,   "[ProductName]"),
            @(12,   "{[2]}{, [3]}{, [4]}"),
            @(13,   "Tipo de mensaje: [1], Argumento: [2]"),
            @(14,   "=== Registro iniciado: [Date]  [Time] ==="),
            @(15,   "=== Registro detenido: [Date]  [Time] ==="),
            @(16,   "Inicio de acción [Time]: [1]."),
            @(17,   "Fin de acción [Time]: [1]. Valor devuelto [2]."),
            @(18,   "Tiempo restante: {[1] minutos }{[2] segundos}"),
            @(19,   "Memoria insuficiente. Cierra otras aplicaciones antes de reintentar."),
            @(20,   "Windows Installer ya no responde."),
            @(21,   "Windows Installer finalizó prematuramente."),
            @(22,   "Espera mientras Windows configura [ProductName]"),
            @(23,   "Recopilando información necesaria..."),
            @(24,   "Quitando versiones anteriores de esta aplicación..."),
            @(25,   "Preparando para quitar versiones anteriores de esta aplicación..."),
            @(32,   "La instalación de [ProductName] se completó correctamente."),
            @(33,   "La instalación de [ProductName] ha fallado."),
            @(1101, "Error al leer el archivo: [2]. Error del sistema [3]."),
            @(1303, "El instalador no tiene privilegios suficientes para acceder a este directorio: [2]."),
            @(1304, "Error al escribir en el archivo: [2]. Comprueba que tienes acceso al directorio."),
            @(1305, "Error al leer el archivo [2]. Comprueba que el archivo existe y puedes acceder a él."),
            @(1306, "Otra aplicación tiene acceso exclusivo al archivo '[2]'. Cierra todas las aplicaciones y pulsa Reintentar."),
            @(1307, "No hay suficiente espacio en disco para instalar el archivo [2]."),
            @(1309, "Error al leer el archivo: [3]. Error del sistema [2]."),
            @(1310, "Error al escribir en el archivo: [3]. Error del sistema [2]."),
            @(1311, "No se encuentra el archivo de origen: [2]."),
            @(1316, "Error de red al intentar leer el archivo [2]."),
            @(1321, "El instalador no tiene privilegios suficientes para modificar el archivo [2]."),
            @(1325, "'[2]' no es un nombre de archivo válido."),
            @(1402, "No se pudo abrir la clave del registro: [2]."),
            @(1406, "No se pudo escribir el valor [2] en la clave [3]."),
            @(1602, "¿Seguro que deseas cancelar?"),
            @(1603, "El archivo [2][3] está siendo utilizado por el proceso [4] (ID: [5]). Ciérralo y reintenta."),
            @(1604, "El producto '[2]' ya está instalado, impidiendo la instalación de este producto."),
            @(1605, "No hay espacio suficiente en el volumen '[2]' para continuar la instalación."),
            @(1606, "No se pudo acceder a la ubicación de red [2]."),
            @(1607, "Las siguientes aplicaciones deben cerrarse antes de continuar la instalación:"),
            @(1704, "Actualmente hay una instalación de [2] suspendida. Debes deshacer los cambios para continuar."),
            @(1706, "No se encuentra el paquete de instalación para [ProductName]."),
            @(1707, "Instalación completada correctamente."),
            @(1708, "Error en la operación de instalación."),
            @(1709, "Producto: [2] -- [3]"),
            @(1714, "No se pudo quitar la versión anterior de [ProductName]."),
            @(1721, "Hay un problema con este paquete de Windows Installer."),
            @(1722, "Hay un problema con este paquete de Windows Installer."),
            @(1909, "No se pudo crear el acceso directo [2]."),
            @(1910, "No se pudo quitar el acceso directo [2]."),
            @(1925, "No tienes privilegios suficientes para completar esta instalación para todos los usuarios. Inicia sesión como administrador y vuelve a intentarlo."),
            @(1926, "No se pudo establecer la seguridad del archivo '[3]'.")
        )
        foreach ($e in $errors) {
            $db.Insert("Error", @("Error","Message"), @([int]$e[0], $e[1]))
        }

        # --- UIText ---
        $uiTexts = @(
            @("bytes", "bytes"),
            @("GB", "GB"),
            @("KB", "KB"),
            @("MB", "MB"),
            @("AbsentPath", ""),
            @("TimeRemaining", "Tiempo restante: {[1] minutos }{[2] segundos}")
        )
        foreach ($u in $uiTexts) {
            $db.Insert("UIText", @("Key","Text"), $u)
        }

        # --- _Validation (esquema oficial de Windows Installer, filtrado a las tablas usadas; evita ICE03) ---
        $validationIdt = Join-Path $PSScriptRoot "_Validation.idt"
        if (Test-Path -LiteralPath $validationIdt) {
            Copy-Item -LiteralPath $validationIdt -Destination (Join-Path $tempWork "_Validation.idt") -Force
            $db.ImportIdt($tempWork, "_Validation.idt")
        } else {
            Write-Warning "No se encontró $validationIdt; el MSI se generará sin tabla _Validation (ICE03)."
        }

        # --- Summary Information Stream ---
        $db.SetSummaryInformation(
            "Instalador de MediaPeek",
            "MediaPeek $Version",
            "MediaPeek",
            "Installer,MSI,MediaPeek",
            "Instalador de MediaPeek - Control multimedia nativo para la bandeja del sistema de Windows (x64)",
            "x64;3082",
            $packageCode,
            500,
            2,
            "MediaPeek MSI Builder"
        )

        $db.Commit()
    } finally {
        $db.Dispose()
    }

    $msiItem = Get-Item -LiteralPath $OutputPath
    Write-Host "MSI generado correctamente: $($msiItem.FullName)"
    Write-Host "  Tamaño: $([Math]::Round($msiItem.Length / 1KB, 1)) KB ($($msiItem.Length) bytes)"
    Write-Host "  Versión: $Version (PE: $exeVersion, Lang: $exeLang)"
    Write-Host "  ProductCode: $productCode"
    Write-Host "  UpgradeCode: $upgradeCode"
    Write-Host "  PackageCode: $packageCode"
} finally {
    if (Test-Path -LiteralPath $tempWork) {
        Remove-Item -LiteralPath $tempWork -Recurse -Force -ErrorAction SilentlyContinue
    }
}
