# kleene packages

The apt and dnf repositories of [kleene](https://github.com/vsdudakov/kleene), a coding agent in your terminal that
also uses your browser. Written by kleene's release workflow: do not edit by hand.

## Ubuntu, Debian

```sh
curl -fsSL https://vsdudakov.github.io/packages/kleene.gpg | sudo tee /usr/share/keyrings/kleene.gpg > /dev/null
echo "deb [signed-by=/usr/share/keyrings/kleene.gpg] https://vsdudakov.github.io/packages/deb stable main" \
  | sudo tee /etc/apt/sources.list.d/kleene.list
sudo apt update && sudo apt install kleene
```

## RHEL, Rocky, Alma (8 and later), Fedora

```sh
sudo curl -fsSLo /etc/yum.repos.d/kleene.repo https://vsdudakov.github.io/packages/rpm/kleene.repo
sudo dnf install kleene
```

## macOS (and Linux) with Homebrew

```sh
brew install vsdudakov/tap/kleene
```

Updates come with `sudo apt upgrade`, `sudo dnf upgrade` or `brew upgrade`. The packages and the indexes are signed
by the key `kleene.asc` here.
