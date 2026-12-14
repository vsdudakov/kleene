# kleene as a Red Hat package; built by build-rpm.sh, which gives the version and the files in SOURCES.
Name:           kleene
Version:        %{kleene_version}
Release:        1
Summary:        A coding agent in your terminal that also uses your browser
License:        Apache-2.0
URL:            https://github.com/vsdudakov/kleene
# (A Rust program, already built: nothing to strip or to make debug packages of.)
%global debug_package %{nil}
%global __strip /bin/true

%description
kleene is a coding agent in your terminal that also uses your browser. It
works with Claude Code, Codex or any OpenAI-compatible model, runs agents,
skills and state-machine flows of your own, and is made for full-stack
developers and 3D artists, with voice.

%install
install -Dm755 %{_sourcedir}/kleene %{buildroot}%{_bindir}/kleene
install -Dm644 %{_sourcedir}/README.md %{buildroot}%{_docdir}/kleene/README.md
install -Dm644 %{_sourcedir}/LICENSE %{buildroot}%{_datadir}/licenses/kleene/LICENSE
install -Dm644 %{_sourcedir}/kleene.png %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/kleene.png

%files
%{_bindir}/kleene
%doc %{_docdir}/kleene/README.md
%license %{_datadir}/licenses/kleene/LICENSE
%{_datadir}/icons/hicolor/256x256/apps/kleene.png
