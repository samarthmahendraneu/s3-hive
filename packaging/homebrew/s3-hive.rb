class S3Hive < Formula
  desc "Self-hosted, peer-to-peer S3-compatible object storage in pure Rust"
  homepage "https://github.com/samarthmahendraneu/s3-hive"
  url "https://github.com/samarthmahendraneu/s3-hive/archive/refs/tags/v0.1.2.tar.gz"
  sha256 "94118ef9711f0936a87b47b957059de06bde0bbfe442a95ad95ab829a1817338"
  license "MIT"
  head "https://github.com/samarthmahendraneu/s3-hive.git", branch: "main"

  depends_on "rust" => :build

  def install
    system "cargo", "install", "--locked", *std_cargo_args(path: "crates/s3-hive")
  end

  test do
    assert_match "s3-hive", shell_output("#{bin}/s3-hive --help")
  end
end
