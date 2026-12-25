@rem Pr00fview runs this one on Windows, and provider.mjs elsewhere.
@set NoDefaultCurrentDirectoryInExePath=1
@node "%~dp0provider.mjs" %*
